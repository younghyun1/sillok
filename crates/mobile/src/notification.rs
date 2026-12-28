//! Native presentation uses an optional public title. Actions use only opaque handles.
use crate::{
    error::{Fault, Result, id},
    gate::Mobile,
};
use jiff::Timestamp;
use sillok::{local::api::Request, vault::delivery::Click};
use uuid::Uuid;

#[derive(uniffi::Record)]
pub struct Alarm {
    pub handle: String,
    pub fire_ms: i64,
    pub strong: bool,
    pub sensitive: bool,
    pub title: Option<String>,
}

impl From<sillok::vault::delivery::Alert> for Alarm {
    fn from(value: sillok::vault::delivery::Alert) -> Self {
        Self {
            handle: value.handle.to_string(),
            fire_ms: value.fire,
            strong: value.strong,
            sensitive: value.sensitive,
            title: value.title.as_deref().map(str::to_owned),
        }
    }
}

#[derive(uniffi::Record)]
pub struct AlarmQueue {
    pub alerts: Vec<Alarm>,
    pub cancel: Vec<String>,
    pub limited: bool,
}

#[derive(uniffi::Enum)]
pub enum AlarmAction {
    Done,
    Snooze,
    Skip,
    Dismiss,
}

#[uniffi::export(async_runtime = "tokio")]
impl Mobile {
    /// A platform wake may race a remote action or a change to reminder preferences.
    pub async fn may_present(&self, handle: String) -> Result<bool> {
        let handle = match id(&handle) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let client = match self.client().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let valid = match client
            .store
            .call(move |vault| vault.may_present(handle, Timestamp::now()))
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(valid)
    }

    /// Resolve the current title only when an Android alarm actually fires.
    pub async fn presentation(&self, handle: String) -> Result<Option<Alarm>> {
        let handle = match id(&handle) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let client = match self.client().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match client
            .store
            .call(move |vault| vault.presentation(handle, Timestamp::now()))
            .await
        {
            Ok(value) => Ok(value.map(Alarm::from)),
            Err(error) => Err(error.into()),
        }
    }

    /// Diff OS requests against a stable reservation set even after a process restart.
    pub async fn horizon(&self, limit: u8) -> Result<AlarmQueue> {
        let client = match self.client().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let result = match client
            .store
            .call(move |vault| vault.horizon(Timestamp::now(), limit))
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(AlarmQueue {
            alerts: result.upcoming.into_iter().map(Alarm::from).collect(),
            cancel: result
                .cancel
                .into_iter()
                .map(|value| value.to_string())
                .collect(),
            limited: result.limited,
        })
    }

    /// Retain failed registrations and cancellations for the next OS wake.
    pub async fn acknowledge(&self, accepted: Vec<String>, removed: Vec<String>) -> Result<()> {
        let client = match self.client().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let accepted = match handles(&accepted) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let removed = match handles(&removed) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match client
            .store
            .call(move |vault| vault.scheduled(&accepted, &removed))
            .await
        {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    pub async fn respond(&self, handle: String, action: AlarmAction) -> Result<()> {
        let handle = match id(&handle) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let click = match action {
            AlarmAction::Done => Click::Done,
            AlarmAction::Snooze => Click::Snooze,
            AlarmAction::Skip => Click::Skip,
            AlarmAction::Dismiss => Click::Dismiss,
        };
        self.write(Request::Click { handle, click }).await
    }
}

/// Reject oversized callbacks before allocating the parsed list.
fn handles(values: &[String]) -> Result<Vec<Uuid>> {
    if values.len() > 64 {
        return Err(Fault::Failed);
    }
    values.iter().map(|v| id(v)).collect()
}
