//! Version checks also apply to trash, category definitions and saved views.
use crate::{
    definition::Definition,
    error::{Fault, Result},
    gate::Mobile,
    library::ItemRef,
};
use sillok::local::api::Request;
use sillok_core::task::Change;
use sillok_forms::mutations::change;

#[uniffi::export(async_runtime = "tokio")]
impl Mobile {
    /// Restoring does not reenable alarms without confirmation.
    pub async fn trash(
        &self,
        target: ItemRef,
        restore: bool,
        confirm_alarms: bool,
        reason: String,
    ) -> Result<()> {
        let key = match target.key() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let base = match target.observed() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let action = if restore {
            Change::Restore {
                item: key.item,
                base,
                confirm_reminders: confirm_alarms,
            }
        } else {
            Change::Trash {
                item: key.item,
                base,
                reason,
            }
        };
        self.write(Request::Save {
            archive: key.archive,
            mutations: vec![change(action)],
        })
        .await
    }

    /// Save a new or existing definition, including its observed version.
    pub async fn organize(&self, input: Definition) -> Result<String> {
        let (archive, key, action) = match input.command() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match self
            .write(Request::Save {
                archive,
                mutations: vec![change(action)],
            })
            .await
        {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(key.to_string())
    }

    pub async fn forget(&self, target: ItemRef, view: bool) -> Result<()> {
        let key = match target.key() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let base = match target.observed() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let action = if view {
            Change::Forget {
                view: key.item,
                base,
            }
        } else {
            Change::Ungroup {
                category: key.item,
                base,
            }
        };
        self.write(Request::Save {
            archive: key.archive,
            mutations: vec![change(action)],
        })
        .await
    }

    /// Store a favorite in the encrypted local draft store. The control is scoped to this profile.
    pub async fn favorite(&self, value: Option<String>) -> Result<String> {
        let state = match self.state().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let key = sillok_core::client::Ref {
            archive: state.personal,
            item: state.profile,
        };
        if let Some(content) = value {
            if content.len() > 128 {
                return Err(Fault::Failed);
            }
            match self.write(Request::Draft { key, content }).await {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        match self.request(Request::Resume(key)).await {
            Ok(sillok::local::api::Reply::Draft(Some(value))) => Ok(value.content),
            Ok(sillok::local::api::Reply::Draft(None)) => Ok(String::new()),
            Err(error) => Err(error),
            _ => Err(Fault::Failed),
        }
    }
}
