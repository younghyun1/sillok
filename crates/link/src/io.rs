//! Bounded HTTP reads. Error bodies and credential-bearing URLs never reach diagnostics.

use crate::{Error, Result};
use reqwest::{Response, StatusCode};
use serde::de::DeserializeOwned;
use zeroize::Zeroizing;

/// Read only successful responses with a hard cap even for chunked transfers.
pub async fn read<T: DeserializeOwned>(mut response: Response, limit: usize) -> Result<T> {
    let status = response.status();
    if !status.is_success() {
        return Err(match status {
            StatusCode::UNAUTHORIZED => Error::Authentication,
            StatusCode::FORBIDDEN => Error::Revoked,
            StatusCode::CONFLICT | StatusCode::PRECONDITION_FAILED => Error::Integrity,
            _ => Error::Rejected(status.as_u16()),
        });
    }
    if response
        .content_length()
        .is_some_and(|len| len > limit as u64)
    {
        return Err(Error::Limit);
    }
    let mut bytes = Zeroizing::new(Vec::new());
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
    let value = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(value)
}
