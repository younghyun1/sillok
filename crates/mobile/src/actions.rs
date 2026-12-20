//! Native action tokens carry the planned slot, never a mutable row number or wall-clock string.
use crate::{
    error::{Fault, Result, id},
    gate::Mobile,
    library::ItemRef,
};
use jiff::{SignedDuration, Timestamp};
use sillok::local::api::Request;
use sillok_core::{
    action::Outcome,
    client::{Occasion, Patch, Target},
    task::Status,
};
use uuid::Uuid;

#[derive(uniffi::Enum)]
pub enum CheckIn {
    Done,
    Skip,
    Snooze,
    Undo,
}

#[derive(uniffi::Enum)]
pub enum EditBatch {
    Complete,
    Reopen,
    Activate,
    Block,
    Attach,
    Detach,
    Due,
    Move,
}

#[uniffi::export(async_runtime = "tokio")]
impl Mobile {
    /// Return the operation ID for accessible Undo even after Today advances to the next slot.
    pub async fn record(
        &self,
        token: String,
        change: CheckIn,
        amount: u32,
        undo: Option<String>,
    ) -> Result<String> {
        if token.len() > 4096 {
            return Err(Fault::Failed);
        }
        let slot: Occasion = match serde_json::from_str(&token) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if !matches!(change, CheckIn::Undo) && !slot.open() {
            return Err(Fault::Conflict);
        }
        let (outcome, supersedes) = match change {
            CheckIn::Done => (Outcome::Done { amount }, None),
            CheckIn::Skip => (Outcome::Skip, None),
            CheckIn::Snooze => {
                let until = match Timestamp::now()
                    .max(slot.slot.when)
                    .checked_add(SignedDuration::from_mins(10))
                {
                    Ok(value) => value,
                    Err(_) => return Err(Fault::Failed),
                };
                (Outcome::Snooze { until }, None)
            }
            CheckIn::Undo => {
                let previous = match undo {
                    Some(value) => {
                        let op = match id(&value) {
                            Ok(value) => value,
                            Err(error) => return Err(error),
                        };
                        Some(op)
                    }
                    None => slot.action,
                };
                if previous.is_none() {
                    return Err(Fault::Conflict);
                }
                (Outcome::Undo, previous)
            }
        };
        let id = Uuid::now_v7();
        match self
            .write(Request::Act {
                id,
                occasion: Box::new(slot),
                outcome,
                supersedes,
            })
            .await
        {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(id.to_string())
    }

    /// Keep batch writes atomic. The returned identities refer to the exact new versions.
    pub async fn patch(
        &self,
        mut rows: Vec<ItemRef>,
        change: EditBatch,
        value: String,
    ) -> Result<Vec<ItemRef>> {
        let Some(first) = rows.first() else {
            return Err(Fault::Failed);
        };
        if rows.len() > 128 {
            return Err("Select up to 128 items.".into());
        }
        let archive = match id(&first.archive) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut targets = Vec::with_capacity(rows.len());
        for row in &mut rows {
            let key = match row.key() {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if key.archive != archive {
                return Err("Select one archive at a time.".into());
            }
            let base = match row.observed() {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let id = Uuid::now_v7();
            row.version = id.to_string();
            targets.push(Target {
                item: key.item,
                base,
                id,
            });
        }
        let action = match change {
            EditBatch::Complete => Patch::Status(Status::Completed),
            EditBatch::Reopen => Patch::Status(Status::Open),
            EditBatch::Activate => Patch::Status(Status::Active),
            EditBatch::Block => Patch::Status(Status::Blocked),
            EditBatch::Attach | EditBatch::Detach => {
                let tag = match id(&value) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                if matches!(change, EditBatch::Attach) {
                    Patch::Attach(tag)
                } else {
                    Patch::Detach(tag)
                }
            }
            EditBatch::Due => {
                let date = match sillok_forms::parse::optional(&value, "Choose a date.") {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                Patch::Due(date)
            }
            EditBatch::Move => {
                let parent = match crate::error::optional(&value) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Patch::Move(parent)
            }
        };
        match self
            .write(Request::Patch {
                archive,
                targets,
                action,
            })
            .await
        {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(rows)
    }

    /// A local mute keeps alarm preferences unchanged on other devices.
    pub async fn mute(&self, target: ItemRef, muted: bool) -> Result<()> {
        let key = match target.key() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        self.write(Request::Mute { key, muted }).await
    }
}
