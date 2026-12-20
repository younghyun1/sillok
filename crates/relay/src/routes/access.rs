//! Token extraction, exact-origin checks and small content-free error responses.

use crate::{
    database::{connect, model::Principal, scope},
    error::{Error, Result},
    service::context::State,
};
use axum::{
    body::Bytes,
    extract::{FromRequest, FromRequestParts, Request},
    http::{HeaderMap, header, request::Parts},
};
use serde::de::DeserializeOwned;
use sillok_wire::authorization::valid;

pub const ACCESS: &str = "__Host-sillok";
pub const REFRESH: &str = "__Host-sillok-renew";

/// Only a same-origin browser can use the cookie route. Native clients use Authorization.
pub fn browser(headers: &HeaderMap, app: &State) -> Result<bool> {
    source(headers, app, false)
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
pub fn cookie(headers: &HeaderMap, name: &str) -> Result<String> {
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
        Some(value) => Ok(value.to_string()),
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
        let mut conn = match connect::acquire(&app.pool).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let actor = match scope::principal(&mut conn, hash).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        drop(conn);
        if !app.limits.allow(2, actor.account, 1800) {
            return Err(Error::Busy);
        }
        Ok(actor)
    }
}

/// Never include malformed payload fragments, serde field values or token contents in a response.
pub struct Body<T>(pub T, pub usize);

impl<T: DeserializeOwned + Send> FromRequest<State> for Body<T> {
    type Rejection = Error;
    async fn from_request(request: Request, app: &State) -> Result<Self> {
        if !request
            .headers()
            .get(header::CONTENT_TYPE)
            .is_some_and(|v| v.as_bytes().starts_with(b"application/json"))
        {
            return Err(Error::Invalid);
        }
        let raw = match Bytes::from_request(request, app).await {
            Ok(value) => value,
            Err(_) => return Err(Error::Limit),
        };
        let decoded = match serde_json::from_slice(&raw) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(Self(decoded, raw.len()))
    }
}
