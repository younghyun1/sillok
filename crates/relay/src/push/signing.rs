//! JWT signing for provider authentication only. No user credential is used by this path.

use crate::error::{Error, Result};
use jsonwebtoken::{EncodingKey, Header};
use serde_json::Value;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

/// Bounded to one short-lived authorization token for each server credential.
pub struct Bearer {
    pub value: Zeroizing<String>,
    expires: Instant,
}

impl Bearer {
    /// Expire well before the provider limit and use monotonic time during wall clock changes.
    pub fn new(token: Zeroizing<String>, seconds: u64) -> Self {
        Self {
            value: token,
            expires: Instant::now() + Duration::from_secs(seconds.min(3000)),
        }
    }
    pub fn fresh(&self) -> bool {
        Instant::now() < self.expires
    }
}

/// Delegate signing to the configured AWS-LC implementation, off the network runtime.
pub async fn sign(
    header: Header,
    claims: Value,
    key: &Arc<EncodingKey>,
) -> Result<Zeroizing<String>> {
    let signer = key.clone();
    match tokio::task::spawn_blocking(move || jsonwebtoken::encode(&header, &claims, &signer)).await
    {
        Ok(Ok(value)) => Ok(Zeroizing::new(value)),
        _ => Err(Error::Config),
    }
}
