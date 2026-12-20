//! Token extraction, exact-origin checks and small content-free error responses.

use crate::service::limit::Traffic;
use crate::{
    error::{Error, Result},
    repository::session::{Principal, Sessions},
    service::context::State,
};
use axum::{
    extract::FromRequestParts,
    http::{HeaderMap, header, request::Parts},
};
use sillok_wire::authorization::valid;
use zeroize::Zeroizing;

pub const ACCESS: &str = "__Host-sillok";
pub const REFRESH: &str = "__Host-sillok-renew";

/// Inspect the channel before reading the request body, without cloning all credentials.
pub struct Browser(pub bool);

impl FromRequestParts<State> for Browser {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, app: &State) -> Result<Self> {
        let web = match source(&parts.headers, app, false) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self(web))
    }
}

/// Origin is mandatory for account ceremonies, including password and passkey registration.
pub struct Ceremony;

impl FromRequestParts<State> for Ceremony {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, app: &State) -> Result<Self> {
        let headers = &parts.headers;
        if headers.contains_key(header::ORIGIN)
            && matches!(source(headers, app, false), Ok(true))
            && headers
                .get(header::CONTENT_TYPE)
                .is_some_and(|v| v == "application/json")
        {
            return Ok(Self);
        }
        Err(Error::Forbidden)
    }
}

/// Only the browser refresh route needs an owned credential while awaiting its proof.
pub struct Renewal(pub Option<Zeroizing<String>>);

impl FromRequestParts<State> for Renewal {
    type Rejection = Error;
    async fn from_request_parts(parts: &mut Parts, app: &State) -> Result<Self> {
        let web = match source(&parts.headers, app, false) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if !web {
            return Ok(Self(None));
        }
        let token = match cookie(&parts.headers, REFRESH) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self(Some(Zeroizing::new(token.to_owned()))))
    }
}

/// EventSource cannot set a custom header. Only the read-only event endpoint may omit it.
fn source(headers: &HeaderMap, app: &State, events: bool) -> Result<bool> {
    let origin = headers.get(header::ORIGIN);
    if origin.is_some_and(|value| value.as_bytes() != app.origin.as_str().as_bytes()) {
        return Err(Error::Forbidden);
    }
    let web = headers
        .get("x-sillok-web")
        .is_some_and(|value| value == "2");
    let same = headers
        .get("sec-fetch-site")
        .is_some_and(|value| value == "same-origin");
    let event_source = events
        && same
        && headers
            .get(header::ACCEPT)
            .is_some_and(|v| v == "text/event-stream");
    if origin.is_some() || web || headers.contains_key(header::COOKIE) || same {
        if (!web && !event_source)
            || (!same && origin.is_none())
            || headers.contains_key(header::AUTHORIZATION)
        {
            return Err(Error::Forbidden);
        }
        return Ok(true);
    }
    Ok(false)
}

/// Refuse duplicated cookies on different paths or malformed token representations.
fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Result<&'a str> {
    let mut value = None;
    for line in headers.get_all(header::COOKIE) {
        let raw = match line.to_str() {
            Ok(v) => v,
            Err(_) => return Err(Error::Unauthorized),
        };
        for pair in raw.split(';') {
            if let Some((key, token)) = pair.trim().split_once('=')
                && key == name
            {
                if value.is_some() || !valid(token) {
                    return Err(Error::Unauthorized);
                }
                value = Some(token);
            }
        }
    }
    match value {
        Some(value) => Ok(value),
        None => Err(Error::Unauthorized),
    }
}

/// Hash an authenticated access token before checking the session table.
fn digest(headers: &HeaderMap, app: &State, events: bool) -> Result<[u8; 32]> {
    let web = match source(headers, app, events) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if web {
        let token = match cookie(headers, ACCESS) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        return Ok(*blake3::hash(token.as_bytes()).as_bytes());
    }
    if headers.get_all(header::AUTHORIZATION).iter().count() != 1 {
        return Err(Error::Unauthorized);
    }
    let value = match headers.get(header::AUTHORIZATION).map(|h| h.to_str()) {
        Some(Ok(raw)) => raw.strip_prefix("Bearer "),
        _ => None,
    };
    match value {
        Some(secret) if valid(secret) => Ok(*blake3::hash(secret.as_bytes()).as_bytes()),
        _ => Err(Error::Unauthorized),
    }
}

impl FromRequestParts<State> for Principal {
    type Rejection = Error;
    async fn from_request_parts(parts: &mut Parts, app: &State) -> Result<Self> {
        let hash = match digest(
            &parts.headers,
            app,
            parts.method == axum::http::Method::GET && parts.uri.path() == "/events",
        ) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let actor = match app.store.resolve(hash).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };

        if !app.limits.allow(Traffic::Account, actor.account) {
            return Err(Error::Busy);
        }
        Ok(actor)
    }
}
