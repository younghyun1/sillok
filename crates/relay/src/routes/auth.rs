//! System-browser login, protected web cookies, rotation and sign-out.

use super::access::{ACCESS, Body, REFRESH, browser, cookie};
use crate::{
    database::{accounts, challenge, model::Principal, sessions},
    error::{Error, Result},
    service::context::{State as App, Wake},
};
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, HeaderValue, header},
    response::{IntoResponse, Response},
};
use sillok_wire::{
    account::Session,
    authorization::{Exchange, Renew, Start, Target},
    web::WebSession,
};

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
    Ok(Json(format!(
        "{}/signin/#{}",
        app.origin.as_str(),
        request.state
    )))
}

/// Consume the PKCE challenge before issuing any credentials.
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
    let (exchange, pending) = match tokio::task::spawn_blocking(move || {
        match exchange.verify(&pending.challenge) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok::<_, Error>((exchange, pending))
    })
    .await
    {
        Ok(Ok(value)) => value,
        _ => return Err(Error::Unauthorized),
    };
    drop(permit);
    let grant = match app.gate.redeem(&pending, &exchange).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if !app.limits.allow(3, grant.user.subject, 12) {
        return Err(Error::Busy);
    }
    let session = match accounts::sign_in(&app.pool, grant, &exchange).await {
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
