//! The authenticated Git head and its receipts are committed with the corresponding events.

use super::{
    mirror::Mirror,
    outbox::Route,
    receipt,
    seal::{self, Sent},
};
use crate::{
    error::SillokError as Error,
    vault::{
        column,
        commit::{self, Session},
        profile::Vault,
    },
};
use jiff::Timestamp;
use rusqlite::params;
use sillok_core::{Error as Domain, policy::Role};
use sillok_wire::{
    mirror::{Opened, valid_id},
    transfer::Upload,
};
use uuid::Uuid;

pub struct Page {
    page: Opened,
    commit: String,
}

impl Mirror {
    /// The Git repository is an untrusted source even when checked out on the same machine.
    pub fn verify(&self, commit: String, raw: &[u8]) -> Result<Page, Error> {
        if !valid_id(&commit) {
            return Err(Domain::Denied.into());
        }
        let page = match self.context.open(raw) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(Page { page, commit })
    }
}

impl Vault {
    /// Already committed service events deduplicate by authenticated identity and exact bytes.
    pub fn mirror_page(
        &mut self,
        mirror: &mut Mirror,
        verified: Page,
        now: Timestamp,
    ) -> Result<(), Error> {
        let Page { page, commit } = verified;
        let scope = mirror.context.roster.roster.scope;
        let id = scope.archive;
        let pin = match mirror.context.roster.pin() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let session = Session {
            account: self.account,
            work: self.work,
            local: false,
            epoch: Some(scope.epoch),
            now,
        };
        let tx = match self.conn.transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let (parent,service)=match tx.query_row("SELECT mirror_head_commit,
            EXISTS(SELECT 1 FROM destination s WHERE s.destination_archive_id=?1 AND s.destination_kind='service')
            FROM destination JOIN archive ON archive_id=destination_archive_id
            LEFT JOIN mirror_head ON mirror_head_archive_id=archive_id
            WHERE destination_kind='git' AND archive_id=?1 AND destination_position=?2 AND archive_kind<>'shared'
            AND archive_checkpoint=?3 AND destination_uri=?4 AND NOT EXISTS(SELECT 1 FROM withdrawn WHERE withdrawn_archive_id=?1)",
            params![id,mirror.context.after,pin,mirror.remote],|r|<(Option<String>,bool)>::try_from(r)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if parent != mirror.context.parent || page.events.len() != page.upload.batch.changes.len() {
            return Err(Domain::Conflict.into());
        }
        let hash = match seal::proof(&tx, &page.upload.checkpoint) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut position = mirror.context.after;
        for (event, change) in page.events.iter().zip(&page.upload.batch.changes) {
            let Some(next) = position.checked_add(1) else {
                return Err(Domain::Limit.into());
            };
            position = next;
            match commit::authorized(&tx, event, session, Role::Owner) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            match seal::persist(&tx, change, hash) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            match receipt::record(&tx, id, Route::Git, event.id, None, now.as_millisecond()) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        match seal::prune(&tx, hash) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if service && page.upload.checkpoint.signer != self.device.id {
            let bytes = match serde_json::to_vec(&page.upload) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            match tx.execute(
                "INSERT INTO forwarding VALUES(?1,?2,?3,?4)",
                params![id, position, scope.epoch, bytes],
            ) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        match tx.execute(
            "INSERT INTO mirror_head VALUES(?1,?2,?3) ON CONFLICT(mirror_head_archive_id)
            DO UPDATE SET mirror_head_commit=?2,mirror_head_name=?3",
            params![id, commit, mirror.branch],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match tx.execute("UPDATE destination SET destination_position=?2 WHERE destination_kind='git' AND destination_archive_id=?1",
            params![id,position]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match receipt::touch(&tx, id, Route::Git, now.as_millisecond()) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        mirror.context.parent = Some(commit);
        mirror.context.after = position;
        Ok(())
    }

    /// Original signed batches from another device are forwarded before dependent local edits.
    pub fn forward(&self, id: Uuid, generation: Uuid) -> Result<Option<(Upload, Sent)>, Error> {
        let mut stmt = match self.conn.prepare_cached(
            "SELECT forwarding_position,forwarding_upload FROM forwarding
             JOIN archive ON archive_id=forwarding_archive_id AND archive_epoch=forwarding_epoch
             WHERE forwarding_archive_id=?1 ORDER BY forwarding_position LIMIT 1",
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut rows = match stmt.query([id]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let row = match rows.next() {
            Ok(Some(value)) => value,
            Ok(None) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let position = match row.get(0) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let bytes = match column::blob(row, 1) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut upload: Upload = match serde_json::from_slice(bytes) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        drop(rows);
        drop(stmt);
        upload.batch.generation = generation;
        let ids = upload
            .batch
            .changes
            .iter()
            .map(|e| e.header.operation)
            .collect();
        Ok(Some((
            upload,
            Sent {
                archive: id,
                ids,
                route: Route::Service,
                generation,
                forwarded: Some(position),
            },
        )))
    }
}
