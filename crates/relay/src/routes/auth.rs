//! System-browser login, protected web cookies, rotation and sign-out.

use super::access::{ACCESS, Body, REFRESH, browser, cookie};
use crate::{
    database::{accounts, challenge, model::Principal, sessions},
    error::{Error, Result},
    service::context::{State as App, Wake},
};
use axum::{
    Json,
    extract::{Query, State},
    http::{HeaderMap, HeaderValue, header},
    response::{IntoResponse, Redirect, Response},
};
use serde::Deserialize;
use sillok_wire::{
    account::Session,
    authorization::{Exchange, Renew, Start, Target},
    web::WebSession,
};
use url::Url;

/// A web page can start only a same-origin web session.
pub async fn begin(
    State(app): State<App>,
    headers: HeaderMap,
    Body(request, _): Body<Start>,
) -> Result<Json<String>> {
    let web = match browser(&headers, &app) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if web != (request.target == Target::Web) {
        return Err(Error::Forbidden);
    }
    match challenge::begin(&app.pool, &request).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let url = match app.provider.authorize(&request) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(Json(url))
}

#[derive(Deserialize)]
pub struct Callback {
    state: String,
    code: String,
    iss: Option<String>,
}

/// The provider callback contains no session or vault secret. The client still needs its code verifier.
pub async fn callback(State(app): State<App>, Query(args): Query<Callback>) -> Result<Redirect> {
    if args.code.is_empty()
        || args.code.len() > 4096
        || args
            .iss
            .as_ref()
            .is_some_and(|value| !app.provider.matches(value))
    {
        return Err(Error::Invalid);
    }
    let pending = match challenge::lookup(&app.pool, &args.state, false).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let raw = match pending.target {
        Target::Desktop => format!("http://127.0.0.1:{}/callback", pending.port),
        Target::Mobile => "sillok://account/callback".into(),
        Target::Web => format!("{}/", app.origin.as_str()),
    };
    let mut target = match Url::parse(&raw) {
        Ok(value) => value,
        Err(_) => return Err(Error::Config),
    };
    target
        .query_pairs_mut()
        .append_pair("state", &args.state)
        .append_pair("code", &args.code);
    Ok(Redirect::to(target.as_str()))
}

/// Consume before external I/O. A failed exchange requires a fresh authorization.
pub async fn complete(
    State(app): State<App>,
    headers: HeaderMap,
    Body(exchange, _): Body<Exchange>,
) -> Result<Response> {
    let web = match browser(&headers, &app) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let permit = match app.crypto.try_acquire() {
        Ok(permit) => permit,
        Err(_) => return Err(Error::Busy),
    };
    let pending = match challenge::lookup(&app.pool, &exchange.state, true).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if web != (pending.target == Target::Web) {
        return Err(Error::Forbidden);
    }
    let exchange = match tokio::task::spawn_blocking(move || {
        match exchange.verify(&pending.challenge) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok::<_, Error>(exchange)
    })
    .await
    {
        Ok(Ok(value)) => value,
        _ => return Err(Error::Unauthorized),
    };
    drop(permit);
    let (subject, at) = match app.provider.exchange(&exchange).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if !app.limits.allow(3, subject, 12) {
        return Err(Error::Busy);
    }
    let session = match accounts::sign_in(&app.pool, subject, &exchange, at).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    app.signal(Wake::Device(session.device));
    response(session, web)
}

/// Renewal cannot extend the original authentication time.
pub async fn renew(
    State(app): State<App>,
    headers: HeaderMap,
    Body(mut request, _): Body<Renew>,
) -> Result<Response> {
    let web = match browser(&headers, &app) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if web {
        if !request.refresh.is_empty() {
            return Err(Error::Forbidden);
        }
        let refresh = match cookie(&headers, REFRESH) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        request.refresh = refresh;
    }
    let _permit = match app.crypto.try_acquire() {
        Ok(permit) => permit,
        Err(_) => return Err(Error::Busy),
    };
    let device = request.device;
    let result = sessions::refresh(&app.pool, request).await;
    let session = match result {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    app.signal(Wake::Device(device));
    response(session, web)
}

/// Cookie clearing is scoped to the exact host. Native clients discard both credentials locally.
pub async fn logout(
    State(app): State<App>,
    actor: Principal,
    headers: HeaderMap,
) -> Result<Response> {
    match sessions::logout(&app.pool, actor).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    app.signal(Wake::Session(actor.login));
    let mut response = Json(()).into_response();
    if matches!(browser(&headers, &app), Ok(true)) {
        match set(&mut response, ACCESS, "", 0) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match set(&mut response, REFRESH, "", 0) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(response)
}

/// Native credentials travel once in the no-store JSON body. Web responses expose metadata only.
fn response(session: Session, web: bool) -> Result<Response> {
    if !web {
        return Ok(Json(session).into_response());
    }
    let mut response = Json(WebSession::from(&session)).into_response();
    match set(&mut response, ACCESS, &session.access, 900) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match set(&mut response, REFRESH, &session.refresh, 30 * 86400) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(response)
}

/// Host-only cookies cannot be overridden by a sibling subdomain.
fn set(response: &mut Response, name: &str, secret: &str, ttl: u32) -> Result<()> {
    let raw = format!("{name}={secret}; Secure; HttpOnly; SameSite=Strict; Path=/; Max-Age={ttl}");
    let mut value = match HeaderValue::from_str(&raw) {
        Ok(value) => value,
        Err(_) => return Err(Error::Config),
    };
    value.set_sensitive(true);
    response.headers_mut().append(header::SET_COOKIE, value);
    Ok(())
}
