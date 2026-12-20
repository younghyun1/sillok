//! Track failed connections without excluding their cost from the paired measurement.
use crate::Result;
use serde::Serialize;
use sillok_link::{
    Error,
    client::User,
    live::{Live, Transport},
};
use std::time::{Duration, Instant};

#[derive(Serialize)]
pub(crate) struct Retry {
    sample: u8,
    code: u16,
    elapsed_us: u64,
}

/// Retry only an unavailable subscription. Never retry a write or change protocol or trust policy.
/// At most three extra attempts per 20 trials leave one subscription for the idle measurement.
#[derive(Default)]
pub(crate) struct Attempts {
    pub retries: Vec<Retry>,
    used: u8,
}

impl Attempts {
    pub async fn subscribe(
        &mut self,
        user: &User<'_>,
        transport: Transport,
        index: u8,
    ) -> Result<Live> {
        if index.is_multiple_of(20) {
            self.used = 0;
        }
        loop {
            let start = Instant::now();
            let error = match user.subscribe(transport).await {
                Ok(value) => return Ok(value),
                Err(error) => error,
            };
            let code = match error {
                Error::Rejected(status) => status,
                Error::Offline => 0,
                _ => return Err(error.into()),
            };
            let elapsed_us = start.elapsed().as_micros() as u64;
            tracing::warn!(
                ?transport,
                sample = index + 1,
                code,
                elapsed_us,
                "Subscription failed"
            );
            if self.used == 3 || !error.is_retryable() || code == 429 {
                return Err(error.into());
            }
            self.retries.push(Retry {
                sample: index + 1,
                elapsed_us,
                code,
            });
            self.used += 1;
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
}
