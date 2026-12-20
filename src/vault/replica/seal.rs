//! Seal exactly once per operation. Persist both the ciphertext and its batch proof before upload.

use super::outbox::{Entry, Pending, Route};
use crate::{
    error::SillokError as Error,
    vault::{archive, profile::Vault},
};
use rusqlite::{Connection, params};
use sillok_core::Error as Domain;
use sillok_wire::{
    PAGE_LIMIT, checkpoint::Checkpoint, device::Device, envelope::Envelope, protocol::Batch,
    transfer::Upload,
};
use uuid::Uuid;

/// A receipt is accepted only for this exact locally saved batch.
pub struct Sent {
    pub(super) archive: Uuid,
    pub(super) generation: Uuid,
    pub(super) ids: Vec<Uuid>,
    pub(super) route: Route,
    pub(super) forwarded: Option<i64>,
}

impl Pending {
    /// Expensive signing runs on the crypto worker, outside the SQLite writer and request runtime.
    pub fn seal(self, device: &Device) -> Result<Upload, Error> {
        let mut changes = Vec::with_capacity(self.entries.len());
        let mut budget = 32_768usize;
        for entry in self.entries {
            let object = match entry {
                Entry::Fresh(event) => {
                    let value = match Envelope::seal(&event, device, &self.key, self.scope) {
                        Ok(value) => value,
                        Err(error) => return Err(error.into()),
                    };
                    value
                }
                Entry::Existing(value) => value,
            };
            if !self.role.allows(object.header.class) {
                return Err(Domain::Denied.into());
            }
            budget = budget.saturating_add(object.sealed.data.len().div_ceil(3) * 4 + 1024);
            if budget > PAGE_LIMIT && !changes.is_empty() {
                break;
            }
            changes.push(object);
        }
        let checkpoint = match Checkpoint::create(device, self.scope, &changes) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let batch = Batch {
            generation: self.generation,
            changes,
        };
        let upload = Upload { batch, checkpoint };
        let size = match serde_json::to_vec(&upload) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match upload.batch.validate(size.len(), size.len() > PAGE_LIMIT) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(upload)
    }
}

impl Vault {
    /// Return the signed request to its worker after the database commit. Retries reuse sealed bytes.
    pub fn stage(&mut self, upload: Upload, route: Route) -> Result<(Upload, Sent), Error> {
        let scope = upload.checkpoint.scope;
        let id = scope.archive;
        let generation = upload.batch.generation;
        let tx = match self.conn.transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let (current, _) = match archive::access(&tx, id, self.account) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if scope != current || self.device.id != upload.checkpoint.signer {
            return Err(Domain::Denied.into());
        }
        let authorized:bool=match tx.query_row("SELECT EXISTS(SELECT 1 FROM destination WHERE destination_archive_id=?1
            AND destination_kind=?2 AND destination_generation=?3) AND NOT EXISTS(SELECT 1 FROM withdrawn WHERE withdrawn_archive_id=?1)",
            params![id,route.label(),generation],|r|r.get(0)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if !authorized {
            return Err(Domain::Denied.into());
        }
        let hash = match proof(&tx, &upload.checkpoint) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut ids = Vec::with_capacity(upload.batch.changes.len());
        for change in &upload.batch.changes {
            if change.header.scope != scope || change.header.device != self.device.id {
                return Err(Domain::Denied.into());
            }
            match persist(&tx, change, hash) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            ids.push(change.header.operation);
        }
        match prune(&tx, hash) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok((
            upload,
            Sent {
                archive: id,
                ids,
                generation,
                route,
                forwarded: None,
            },
        ))
    }
}

/// One checkpoint may authenticate multiple independent delivery slices.
pub(super) fn proof(conn: &Connection, checkpoint: &Checkpoint) -> Result<[u8; 32], Error> {
    let data = match serde_json::to_vec(checkpoint) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let key = *blake3::hash(&data).as_bytes();
    let mut stmt =
        match conn.prepare_cached("INSERT INTO artifact VALUES(?1,?2) ON CONFLICT DO NOTHING") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
    match stmt.execute(params![key, data]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(key)
}

/// Byte equality is required even when the operation already exists via the other transport.
pub(super) fn persist(conn: &Connection, object: &Envelope, hash: [u8; 32]) -> Result<(), Error> {
    let scope = object.header.scope;
    let id = object.header.operation;
    let bytes = match serde_json::to_vec(object) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut stmt = match conn
        .prepare_cached("INSERT INTO sealed VALUES(?1,?2,?3,?4) ON CONFLICT DO NOTHING")
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let created = match stmt.execute(params![scope.archive, id, scope.epoch, bytes]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    drop(stmt);
    if created == 0 {
        let mut check=match conn.prepare_cached("SELECT sealed_epoch=?3 AND sealed_data=?4 FROM sealed WHERE sealed_archive_id=?1 AND sealed_operation=?2") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let same: bool =
            match check.query_row(params![scope.archive, id, scope.epoch, bytes], |r| r.get(0)) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
        if !same {
            return Err(Domain::Collision.into());
        }
    }
    let mut link =
        match conn.prepare_cached("INSERT INTO witness VALUES(?1,?2,?3) ON CONFLICT DO NOTHING") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
    match link.execute(params![scope.archive, id, hash]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// A retry may sign the same objects again. Discard any unreferenced new proof immediately.
pub(super) fn prune(conn: &Connection, hash: [u8; 32]) -> Result<(), Error> {
    let mut stmt=match conn.prepare_cached("DELETE FROM artifact WHERE artifact_hash=?1 AND NOT EXISTS(SELECT 1 FROM witness WHERE witness_hash=?1)") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match stmt.execute([hash]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
