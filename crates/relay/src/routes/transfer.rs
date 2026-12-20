//! Only sealed change routes can opt into a binary representation.
use crate::error::{Error, Result};
use axum::{
    body::Bytes,
    extract::{FromRequest, FromRequestParts, Request},
    http::{HeaderMap, header, request::Parts},
};
use sillok_wire::{
    codec::{BINARY, Codec},
    transfer::Upload,
};

pub struct AcceptPage(pub Codec);
pub struct UploadBody(pub Upload, pub usize);

/// A wildcard, a quality parameter or an ambiguous header keeps the JSON default.
fn accepts_binary(headers: &HeaderMap) -> bool {
    let mut values = headers.get_all(header::ACCEPT).iter();
    matches!((values.next(), values.next()), (Some(value), None)
        if value.as_bytes().trim_ascii().eq_ignore_ascii_case(BINARY.as_bytes()))
}

impl<S: Send + Sync> FromRequestParts<S> for AcceptPage {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self> {
        if accepts_binary(&parts.headers) {
            Ok(Self(Codec::BinaryV1))
        } else {
            Ok(Self(Codec::Json))
        }
    }
}

impl<S: Send + Sync> FromRequest<S> for UploadBody {
    type Rejection = Error;

    /// Authentication and the route-specific body limit precede all decoding.
    async fn from_request(request: Request, app: &S) -> Result<Self> {
        let headers = request.headers();
        let codec = if super::input::is_json(headers) {
            Codec::Json
        } else if headers
            .get(header::CONTENT_TYPE)
            .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(BINARY.as_bytes()))
        {
            Codec::BinaryV1
        } else {
            return Err(Error::Invalid);
        };
        let raw = match Bytes::from_request(request, app).await {
            Ok(value) => value,
            Err(_) => return Err(Error::Limit),
        };
        let size = raw.len();
        let upload = if size <= 32 * 1024 {
            codec.read_upload(&raw)
        } else {
            match tokio::task::spawn_blocking(move || codec.read_upload(&raw)).await {
                Ok(value) => value,
                Err(_) => return Err(Error::Unavailable),
            }
        };
        match upload {
            Ok(value) => Ok(Self(value, size)),
            Err(sillok_wire::Error::Limit) => Err(Error::Limit),
            Err(_) => Err(Error::Invalid),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn only_one_explicit_media_type_selects_binary() {
        let mut headers = HeaderMap::new();
        assert!(!accepts_binary(&headers));
        for legacy in [
            "*/*",
            "application/json",
            "application/vnd.sillok.transfer.v1;q=0",
            "application/vnd.sillok.transfer.v11",
        ] {
            headers.insert(header::ACCEPT, HeaderValue::from_static(legacy));
            assert!(!accepts_binary(&headers));
        }
        headers.insert(header::ACCEPT, HeaderValue::from_static(BINARY));
        assert!(accepts_binary(&headers));
        headers.append(header::ACCEPT, HeaderValue::from_static("application/json"));
        assert!(!accepts_binary(&headers));
    }
}
