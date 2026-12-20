//! Navigation has a fixed archive cap. Entries are never joined to per-row requests.
use crate::{
    error::{Fault, Result, id},
    gate::Mobile,
};
use sillok::{
    local::api::{Reply, Request, State},
    vault::archive::role_name,
};
use sillok_core::client::Ref;
use uuid::Uuid;

#[derive(uniffi::Record)]
pub struct LibraryState {
    pub personal: String,
    pub work: String,
    pub account: String,
    pub device: String,
    pub generation: i64,
    pub archives: Vec<Book>,
    pub categories: Vec<Choice>,
    pub views: Vec<Choice>,
}

#[derive(uniffi::Record)]
pub struct Book {
    pub archive: String,
    pub name: String,
    pub kind: String,
    pub role: String,
    pub partial: bool,
    pub epoch: i64,
}

#[derive(uniffi::Record)]
pub struct Choice {
    pub archive: String,
    pub key: String,
    pub version: String,
    pub name: String,
}

#[derive(uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct ItemRef {
    pub archive: String,
    pub item: String,
    pub version: String,
}

impl ItemRef {
    pub fn key(&self) -> Result<Ref> {
        let archive = match id(&self.archive) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let item = match id(&self.item) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Ref { archive, item })
    }

    pub fn observed(&self) -> Result<Uuid> {
        id(&self.version)
    }
}

impl Mobile {
    pub(crate) async fn state(&self) -> Result<Box<State>> {
        match self.request(Request::State).await {
            Ok(Reply::State(value)) => Ok(value),
            Err(e) => Err(e),
            _ => Err(Fault::Failed),
        }
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl Mobile {
    pub async fn library(&self) -> Result<LibraryState> {
        let state = match self.state().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let archives = state
            .archives
            .into_iter()
            .map(|a| Book {
                archive: a.scope.archive.to_string(),
                name: a.name,
                kind: a.kind,
                role: role_name(a.role).into(),
                partial: a.partial,
                epoch: a.scope.epoch,
            })
            .collect();
        let categories = state
            .catalog
            .groups
            .into_iter()
            .map(|(a, v, g)| Choice {
                archive: a.to_string(),
                key: g.id.to_string(),
                version: v.to_string(),
                name: g.name.to_string(),
            })
            .collect();
        let views = state
            .catalog
            .views
            .into_iter()
            .map(|(a, v, f)| Choice {
                archive: a.to_string(),
                key: f.id.to_string(),
                version: v.to_string(),
                name: f.name.to_string(),
            })
            .collect();
        Ok(LibraryState {
            personal: state.personal.to_string(),
            work: state.work.to_string(),
            account: state.account.to_string(),
            device: state.device.to_string(),
            generation: state.generation,
            archives,
            categories,
            views,
        })
    }

    pub async fn new_archive(&self, name: String, shared: bool) -> Result<String> {
        match self.request(Request::Archive { name, shared }).await {
            Ok(Reply::Archive(archive)) => Ok(archive.to_string()),
            Err(e) => Err(e),
            _ => Err(Fault::Failed),
        }
    }
}
