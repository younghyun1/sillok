//! One instance per dedicated worker. The main thread never receives a raw SQLite page or a key.
use crate::{
    blocks::Index,
    error::{Error, Result},
    flow::Flow,
    lease,
};
use sillok::vault::profile::Vault;
use sillok_wire::local::Kit;
use uuid::Uuid;
use wasm_bindgen::prelude::*;

type Export<T> = std::result::Result<T, JsError>;

#[path = "unlock.rs"]
mod unlock;

/// Persistent state lives in the encrypted snapshot. Each HTTP round has a single continuation.
#[wasm_bindgen]
pub struct Browser {
    index: Option<Index>,
    vault: Vault,
    flow: Flow,
    saved: Option<u64>,
}

impl Browser {
    /// Force an initial checkpoint to handle migrations and recovery.
    fn ready(index: Index, vault: Vault) -> Self {
        Self {
            index: Some(index),
            vault,
            flow: Flow::default(),
            saved: None,
        }
    }

    /// Skip read-only checkpoints. A staged commit must be acknowledged before the next operation.
    fn delta(&mut self) -> Result<Option<String>> {
        let Some(index) = &mut self.index else {
            return Err(Error::Invalid);
        };
        if !index.ready() {
            return Err(Error::Pending);
        }
        let changed = self.vault.changes();
        if self.saved == Some(changed) {
            return Ok(None);
        }
        let bytes = match self.vault.image() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let update = match index.stage(&bytes) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Some(update) = update else {
            self.saved = Some(changed);
            return Ok(None);
        };
        let encoded = match serde_json::to_string(&update) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(Some(encoded))
    }
}

#[wasm_bindgen]
impl Browser {
    /// Synthetic mode has no disk key and cannot start a network operation.
    pub fn example(zone: &str) -> Export<Self> {
        let vault = match crate::local::synthetic(zone) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
            index: None,
            vault,
            flow: Flow::default(),
            saved: None,
        })
    }

    /// Start an empty account. Initial persistence uses a compare-and-set with an absent base.
    #[wasm_bindgen(constructor)]
    pub fn new(password: &str, recovery: &str) -> Export<Self> {
        let index = match create(password, recovery) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let vault = match open(&index, None) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(Self::ready(index, vault))
    }

    /// Return a bounded incremental encrypted snapshot or no work for read-only requests.
    pub fn stage(&mut self) -> Export<Option<String>> {
        let delta = match self.delta() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(delta)
    }

    /// Export a single sealed record so full imports and rekeys fit within JS string limits.
    pub fn packet(&mut self, position: usize) -> Export<String> {
        let Some(index) = self.index.as_mut() else {
            return Err(Error::Invalid.into());
        };
        let bytes = match self.vault.image() {
            Ok(value) => value,
            Err(error) => return Err(Error::Vault(error).into()),
        };
        let packet = match index.packet(&bytes, position) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match serde_json::to_string(&packet) {
            Ok(value) => Ok(value),
            Err(error) => Err(Error::Json(error).into()),
        }
    }

    /// Acknowledge only a completed durable IndexedDB transaction.
    pub fn published(&mut self, revision: &str) -> Export<()> {
        let id = match Uuid::parse_str(revision) {
            Ok(value) => value,
            Err(_) => return Err(Error::Invalid.into()),
        };
        let Some(index) = &mut self.index else {
            return Err(Error::Invalid.into());
        };
        match index.published(id) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        self.saved = Some(self.vault.changes());
        Ok(())
    }

    /// Wrap the database key for this trusted browser after a durable unlock.
    pub fn remember(&self, material: &mut [u8]) -> Export<String> {
        let wrapping = match lease::take(material) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let Some(index) = self.index.as_ref() else {
            return Err(Error::Invalid.into());
        };
        if !index.ready() {
            return Err(Error::Pending.into());
        }
        let identity = lease::Identity {
            account: self.vault.account(),
            device: self.vault.device(),
        };
        match lease::seal(index, wrapping, identity) {
            Ok(value) => Ok(value),
            Err(error) => Err(error.into()),
        }
    }

    /// Serve local requests between network steps, even when the relay is offline.
    pub fn dispatch(&mut self, kind: &str, body: &str) -> Export<String> {
        if self.index.as_ref().is_some_and(|i| !i.ready()) {
            return Err(Error::Pending.into());
        }
        if body.len() > 256 * 1024 {
            return Err(Error::Limit.into());
        }
        let response = match crate::local::run(&mut self.vault, kind, body) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(response)
    }

    /// Directly pass the response text to Rust to avoid re-encoding signed data in JavaScript.
    pub fn network(&mut self, kind: &str, body: &str, origin: &str) -> Export<String> {
        if self.index.as_ref().is_none_or(|i| !i.ready()) {
            return Err(Error::Pending.into());
        }
        let result = match self.flow.drive(&mut self.vault, kind, body, origin) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(result)
    }
}

/// Map all internal errors into the short set exposed at the boundary.
fn create(password: &str, recovery: &str) -> Result<Index> {
    let kit = match Kit::parse(recovery) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Index::create(password, &kit)
}

/// Validate the profile binding inside the decrypted image.
fn open(index: &Index, bytes: Option<&[u8]>) -> Result<Vault> {
    let vault = match Vault::memory(index.profile(), bytes) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(vault)
}

/// Never return SQL errors or the local schema to JavaScript.
fn doctor(vault: &Vault) -> Result<()> {
    match vault.doctor() {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Decode a bounded value without exporting parser diagnostics.
pub(crate) fn decode<T: serde::de::DeserializeOwned>(body: &str) -> Result<T> {
    let result = match serde_json::from_str(body) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(result)
}
