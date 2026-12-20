//! System-browser login, protected web cookies, rotation and sign-out.

use super::{
    access::{ACCESS, Browser, REFRESH, Renewal},
    input::Body,
};
use crate::service::limit::Traffic;
use crate::{
    error::{Error, Result},
    repository::{
        auth::{Logins, Refresh},
        session::Principal,
    },
    service::context::{State as App, Wake},
};
use axum::{
    Json,
    extract::State,
    http::{HeaderValue, header},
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
    Browser(web): Browser,
    Body(request, _): Body<Start, true>,
) -> Result<Json<String>> {
    if web != (request.target == Target::Web) {
        return Err(Error::Forbidden);
    }
    match app.store.begin(&request).await {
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
    Browser(web): Browser,
    Body(exchange, _): Body<Exchange, true>,
) -> Result<Response> {
    let pending = match app.store.challenge(&exchange.state, true).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if web != (pending.target == Target::Web) {
        return Err(Error::Forbidden);
    }
    let (exchange, pending) = match crate::service::work::blocking(&app.crypto, move || {
        match exchange.verify(&pending.challenge) {
            Ok(_) => {}
            Err(_) => return Err(Error::Unauthorized),
        }
        Ok((exchange, pending))
    })
    .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let grant = match app.gate.redeem(&pending, &exchange).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if !app.limits.allow(Traffic::Exchange, grant.user.subject) {
        return Err(Error::Busy);
    }
    let result = app
        .publish(move |service| async move {
            let session = match service.store.sign_in(grant, &exchange).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            service.signal(Wake::Device(session.device));
            Ok(session)
        })
        .await;
    match result {
        Ok(session) => response(session, web),
        Err(error) => Err(error),
    }
}

/// Renewal cannot extend the original authentication time.
pub async fn renew(
    State(app): State<App>,
    Renewal(token): Renewal,
    Body(mut request, _): Body<Renew, true>,
) -> Result<Response> {
    let web = token.is_some();
    if let Some(mut token) = token {
        if !request.refresh.is_empty() {
            return Err(Error::Forbidden);
        }
        request.refresh = std::mem::take(&mut *token);
    }
    let result = app
        .publish(move |service| async move {
            let permit = match service.crypto.try_acquire() {
                Ok(value) => value,
                Err(_) => return Err(Error::Busy),
            };
            let refresh = match service.store.refresh(request).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            drop(permit);
            match refresh {
                Refresh::Rotated(session) => {
                    service.signal(Wake::Device(session.device));
                    Ok(session)
                }
                Refresh::Reused(login) => {
                    service.signal(Wake::Session(login));
                    Err(Error::Unauthorized)
                }
            }
        })
        .await;
    match result {
        Ok(session) => response(session, web),
        Err(error) => Err(error),
    }
}

/// Cookie clearing is scoped to the exact host. Native clients discard both credentials locally.
pub async fn logout(
    State(app): State<App>,
    actor: Principal,
    Browser(web): Browser,
) -> Result<Response> {
    let result = app
        .publish(move |service| async move {
            match service.store.logout(actor).await {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            service.signal(Wake::Session(actor.login));
            Ok(())
        })
        .await;
    match result {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let mut response = Json(()).into_response();
    if web {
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
