//! A native prompt carries a bounded, optimistic schedule token. Opening it never writes a revision.
use crate::{
    error::{Fault, Result},
    gate::Mobile,
};
use sillok::local::api::Request;
use sillok_core::client::Travel;

#[derive(uniffi::Record)]
pub struct TravelPrompt {
    pub title: String,
    pub previous: String,
    pub zone: String,
    pub next_ms: i64,
    pub token: String,
}

impl TravelPrompt {
    /// Bind the exact preview without asking Swift or Kotlin to reproduce recurrence rules.
    pub(crate) fn new(travel: Travel) -> Result<Self> {
        let token = match serde_json::to_string(&travel.request) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
            title: travel.title,
            previous: travel.previous,
            zone: travel.request.zone,
            next_ms: travel.request.next_ms,
            token,
        })
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl Mobile {
    /// Local dismissal leaves every linked device's schedule unchanged.
    pub async fn relocate(&self, token: String, apply: bool) -> Result<()> {
        if token.len() > 2048 {
            return Err(Fault::Failed);
        }
        let request = match serde_json::from_str(&token) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        self.write(Request::Travel { request, apply }).await
    }
}
