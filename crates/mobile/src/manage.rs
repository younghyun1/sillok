//! Version checks also apply to trash, category definitions and saved views.
use crate::{
    error::{Fault, Result, id, optional},
    gate::Mobile,
    library::ItemRef,
};
use sillok::local::api::Request;
use sillok_core::{
    task::{Category, Change, Label},
    view::{Grouping, Predicate, View},
};
use sillok_forms::mutations::change;
use uuid::Uuid;

#[derive(uniffi::Record)]
pub struct Definition {
    pub archive: String,
    pub name: String,
    pub parent: String,
    pub tag: String,
    pub category: String,
    pub recurring: bool,
    pub saved_view: bool,
}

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

    /// Create a named category or a compact saved filter.
    pub async fn organize(&self, input: Definition) -> Result<String> {
        let archive = match id(&input.archive) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let key = Uuid::now_v7();
        let name = match Label::try_new(input.name) {
            Ok(value) => value,
            Err(_) => return Err("Choose a name up to 96 characters.".into()),
        };
        let action = if input.saved_view {
            let mut all = Vec::new();
            if input.recurring {
                all.push(Predicate::Recurring);
            }
            if !input.tag.is_empty() {
                all.push(Predicate::Tag(input.tag));
            }
            let category = match optional(&input.category) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if let Some(value) = category {
                all.push(Predicate::Category(value));
            }
            if all.is_empty() {
                return Err("Choose a category, tag or recurring items.".into());
            }
            let view = View {
                id: key,
                name,
                all,
                any: Vec::new(),
                exclude: Vec::new(),
                compact: true,
                position: 0,
                group: Grouping::None,
            };
            Change::Filter { base: None, view }
        } else {
            let parent = match optional(&input.parent) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let category = Category {
                id: key,
                name,
                parent,
                icon: String::new(),
                accent: None,
                position: 0,
            };
            Change::Group {
                base: None,
                category,
            }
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
