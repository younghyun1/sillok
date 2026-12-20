//! Bounded HTTP reads. Error bodies and credential-bearing URLs never reach diagnostics.

use crate::{Error, Result};
use reqwest::{Response, StatusCode};
use serde::de::DeserializeOwned;
use zeroize::Zeroizing;

/// Read only successful responses with a hard cap even for chunked transfers.
pub async fn read<T: DeserializeOwned>(response: Response, limit: usize) -> Result<T> {
    let bytes = match body(response, limit).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match serde_json::from_slice(&bytes) {
        Ok(value) => Ok(value),
        Err(error) => Err(error.into()),
    }
}

/// Surface explicit trust, authorization and reconciliation failures before consuming a stream.
pub fn check(status: StatusCode) -> Result<()> {
    if !status.is_success() {
        return Err(match status {
            StatusCode::UNAUTHORIZED => Error::Authentication,
            StatusCode::FORBIDDEN => Error::Revoked,
            StatusCode::CONFLICT | StatusCode::PRECONDITION_FAILED => Error::Integrity,
            _ => Error::Rejected(status.as_u16()),
        });
    }
    Ok(())
}

/// Keep the actual received length available for per-page limits, including chunked responses.
pub(crate) async fn body(mut response: Response, limit: usize) -> Result<Zeroizing<Vec<u8>>> {
    match check(response.status()) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let capacity = match response.content_length() {
        Some(len) if len > limit as u64 => return Err(Error::Limit),
        Some(len) => len as usize,
        None => 0,
    };
    let mut bytes = Zeroizing::new(Vec::with_capacity(capacity));
    loop {
        let part = match response.chunk().await {
            Ok(Some(value)) => value,
            Ok(None) => break,
            Err(error) => return Err(Error::Request(error.without_url())),
        };
        if bytes.len().saturating_add(part.len()) > limit {
            return Err(Error::Limit);
        }
        bytes.extend_from_slice(&part);
    }
    Ok(bytes)
}
