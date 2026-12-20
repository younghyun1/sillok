//! The same validated snooze range is used for system, date picker and preset actions.
use crate::{
    error::{Fault, Result},
    gate::Mobile,
};
use jiff::Timestamp;
use sillok::{
    local::api::{Reply, Request},
    vault::snooze::Bounds,
};
use sillok_core::{action::Outcome, client::Occasion};
use uuid::Uuid;

#[derive(uniffi::Record)]
pub struct DelayRange {
    pub after_ms: i64,
    pub through_ms: i64,
    pub constrained: bool,
}

pub(crate) fn parse(token: &str) -> Result<Occasion> {
    if token.len() > 4096 {
        return Err(Fault::Failed);
    }
    let slot = match serde_json::from_str(token) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(slot)
}

impl Mobile {
    pub(crate) async fn bounds(&self, at: Occasion) -> Result<Bounds> {
        let reply = match self.request(Request::Snooze(Box::new(at))).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match reply {
            Reply::Snooze(value) => Ok(value),
            _ => Err(Fault::Failed),
        }
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl Mobile {
    /// Keep the chosen occurrence fixed while system UI owns the screen.
    pub async fn snooze_range(&self, token: String) -> Result<DelayRange> {
        let slot = match parse(&token) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let value = match self.bounds(slot).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(DelayRange {
            after_ms: value.after.as_millisecond(),
            through_ms: value.through.as_millisecond(),
            constrained: value.constrained,
        })
    }

    /// The owner checks time, membership and revision again inside the storage transaction.
    pub async fn snooze_until(&self, token: String, until_ms: i64) -> Result<String> {
        let slot = match parse(&token) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let until = match Timestamp::from_millisecond(until_ms) {
            Ok(value) => value,
            Err(_) => {
                return Err(Fault::Invalid {
                    detail: "Choose another time.".into(),
                });
            }
        };
        let id = Uuid::now_v7();
        match self
            .write(Request::Act {
                id,
                occasion: Box::new(slot),
                outcome: Outcome::Snooze { until },
                supersedes: None,
            })
            .await
        {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(id.to_string())
    }
}
