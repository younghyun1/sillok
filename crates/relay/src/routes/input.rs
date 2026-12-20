//! Decode bounded request inputs without reflecting user-controlled strings on failure.

use crate::error::{Error, Result};
use axum::{
    body::Bytes,
    extract::{self, FromRequest, FromRequestParts, Request},
    http::{HeaderMap, header, request::Parts},
};
use serde::de::DeserializeOwned;
use zeroize::Zeroize;

/// Interpretation of the request host, security context and body type must be unambiguous.
/// Cookie legitimately spans multiple lines under HTTP/2. The token parser counts named pairs.
pub(super) fn unambiguous(headers: &HeaderMap) -> bool {
    [
        "host",
        "origin",
        "sec-fetch-site",
        "x-sillok-web",
        "content-type",
        "authorization",
    ]
    .iter()
    .all(|name| headers.get_all(*name).iter().nth(1).is_none())
}

/// Axum's detailed extraction errors may include supplied values. Keep the stable API error here.
pub struct Path<T>(pub T);

impl<S: Send + Sync, T: DeserializeOwned + Send> FromRequestParts<S> for Path<T> {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self> {
        match extract::Path::<T>::from_request_parts(parts, state).await {
            Ok(extract::Path(value)) => Ok(Self(value)),
            Err(_) => Err(Error::Invalid),
        }
    }
}

/// A malformed or repeated cursor field cannot be interpreted as an empty range.
pub struct Query<T>(pub T);

impl<S: Send + Sync, T: DeserializeOwned + Send> FromRequestParts<S> for Query<T> {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self> {
        match extract::Query::<T>::from_request_parts(parts, state).await {
            Ok(extract::Query(value)) => Ok(Self(value)),
            Err(_) => Err(Error::Invalid),
        }
    }
}

/// Only UTF-8 JSON is supported. Do not accept a media type by prefix.
pub(super) fn is_json(headers: &HeaderMap) -> bool {
    let Some(raw) = headers.get(header::CONTENT_TYPE) else {
        return false;
    };
    let mut parts = raw.as_bytes().split(|&byte| byte == b';');
    if !parts
        .next()
        .is_some_and(|kind| kind.trim_ascii().eq_ignore_ascii_case(b"application/json"))
    {
        return false;
    }
    match parts.next() {
        None => true,
        Some(value) => {
            let param = value.trim_ascii();
            (param.eq_ignore_ascii_case(b"charset=utf-8")
                || param.eq_ignore_ascii_case(b"charset=\"utf-8\""))
                && parts.next().is_none()
        }
    }
}

/// Preserve the wire size for quota checks. Erase owned authentication and registration buffers
/// after decoding, including malformed JSON. Shared transport buffers cannot safely be overwritten.
pub struct Body<T, const SENSITIVE: bool = false>(pub T, pub usize);

impl<S: Send + Sync, T: DeserializeOwned + Send, const SENSITIVE: bool> FromRequest<S>
    for Body<T, SENSITIVE>
{
    type Rejection = Error;

    async fn from_request(request: Request, app: &S) -> Result<Self> {
        if !is_json(request.headers()) {
            return Err(Error::Invalid);
        }
        let raw = match Bytes::from_request(request, app).await {
            Ok(value) => value,
            Err(_) => return Err(Error::Limit),
        };
        let size = raw.len();
        let decoded = serde_json::from_slice(&raw);
        if SENSITIVE && let Ok(mut bytes) = raw.try_into_mut() {
            bytes.as_mut().zeroize();
        }
        match decoded {
            Ok(value) => Ok(Self(value, size)),
            Err(_) => Err(Error::Invalid),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body as Payload, http::HeaderValue};
    use sillok_wire::transfer::Range;

    #[test]
    fn reject_ambiguous_control_fields_but_allow_split_cookies() {
        let mut headers = HeaderMap::new();
        let proof = HeaderValue::from_static("test");
        headers.append(header::COOKIE, proof.clone());
        headers.append(header::COOKIE, proof.clone());
        assert!(unambiguous(&headers));
        for field in [
            "host",
            "origin",
            "sec-fetch-site",
            "x-sillok-web",
            "content-type",
            "authorization",
        ] {
            headers.append(field, proof.clone());
            assert!(unambiguous(&headers));
            headers.append(field, proof.clone());
            assert!(!unambiguous(&headers));
            headers.remove(field);
        }
    }

    #[tokio::test]
    async fn reject_wrong_media_type_and_hide_invalid_values() -> Result<()> {
        for (kind, good) in [
            ("application/json", true),
            ("Application/Json; charset=UTF-8", true),
            ("application/jsonx", false),
            ("application/json; charset=latin1", false),
            ("text/plain", false),
        ] {
            let mut request = Request::new(Payload::from("123"));
            request
                .headers_mut()
                .insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
            let decoded = Body::<u64, true>::from_request(request, &()).await;
            assert_eq!(matches!(decoded, Ok(Body(123, 3))), good);
        }
        let mut input = Request::new(Payload::from("\"opaque-value\""));
        input.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        assert!(matches!(
            Body::<u64, true>::from_request(input, &()).await,
            Err(Error::Invalid)
        ));
        let input = match Request::builder().uri("/path?after=opaque-value").body(()) {
            Ok(value) => value,
            Err(_) => return Err(Error::Invalid),
        };
        let (mut parts, ()) = input.into_parts();
        assert!(matches!(
            Query::<Range>::from_request_parts(&mut parts, &()).await,
            Err(Error::Invalid)
        ));
        Ok(())
    }
}
