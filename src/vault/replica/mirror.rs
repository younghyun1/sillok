//! Private-only fallback destinations and independent, epoch-scoped Git heads.

use super::keys;
use crate::{
    error::SillokError as Error,
    vault::{archive, files, profile::Vault},
};
use rusqlite::{OptionalExtension, params};
use sillok_core::{Error as Domain, policy::Role};
use sillok_wire::mirror::Context;
use std::path::PathBuf;
use uuid::Uuid;

/// Only the private Git worker consumes this record. The public UI sees destination status.
pub struct Mirror {
    pub remote: String,
    pub branch: String,
    pub cache: PathBuf,
    pub context: Context,
}

impl Vault {
    /// A no-op fetch still indicates successful contact with the pinned private branch.
    pub fn mirror_seen(&mut self, id: Uuid, now: jiff::Timestamp) -> Result<(), Error> {
        let tx = match self.conn.transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match super::receipt::touch(&tx, id, super::outbox::Route::Git, now.as_millisecond()) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    /// New branches never reuse a legacy plaintext layout or silently repoint an existing mirror.
    pub fn configure_mirror(&mut self, id: Uuid, remote: Option<&str>) -> Result<(), Error> {
        let (scope, role) = match archive::access(&self.conn, id, self.account) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let private: bool = match self.conn.query_row(
            "SELECT archive_kind<>'shared' FROM archive WHERE archive_id=?1",
            [id],
            |r| r.get(0),
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if !private || role != Role::Owner {
            return Err(Domain::Denied.into());
        }
        if remote.is_some() && scope.epoch == 1 {
            match self.genesis(id) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        let tx = match self.conn.transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match remote {
            Some(url) => {
                if url.is_empty() || url.len() > 4096 {
                    return Err(Domain::Limit.into());
                }
                let changed=match tx.execute("INSERT INTO destination(destination_archive_id,destination_kind,destination_uri,destination_generation,destination_strict)
                    VALUES(?1,'git',?2,?3,1) ON CONFLICT(destination_archive_id,destination_kind)
                    DO UPDATE SET destination_failure=NULL WHERE destination_uri=excluded.destination_uri",
                    params![id,url,scope.stream]) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                if changed != 1 {
                    return Err(Error::operation(
                        "mirror_pinned",
                        "Disconnect the previous private Git destination first.",
                    ));
                }
                match keys::queue(&tx, id, "git") {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                match tx.execute("DELETE FROM outbox WHERE outbox_archive_id=?1 AND outbox_kind='git' AND EXISTS(
                    SELECT 1 FROM sealed WHERE sealed_archive_id=?1 AND sealed_operation=outbox_operation AND sealed_epoch<>?2)",
                    params![id,scope.epoch]) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
            }
            None => {
                match tx.execute("DELETE FROM destination WHERE destination_archive_id=?1 AND destination_kind='git'",[id]) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                match tx.execute(
                    "DELETE FROM mirror_head WHERE mirror_head_archive_id=?1",
                    [id],
                ) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
            }
        }
        match tx.execute(
            "UPDATE profile SET profile_generation=profile_generation+1",
            [],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    /// A broken origin pin, authentication failure or member removal never selects Git automatically.
    pub fn mirror_ids(&self) -> Result<Vec<Uuid>, Error> {
        let mut stmt=match self.conn.prepare_cached("SELECT g.destination_archive_id FROM destination g
            JOIN destination s ON s.destination_archive_id=g.destination_archive_id AND s.destination_kind='service'
            JOIN archive ON archive_id=g.destination_archive_id AND archive_kind<>'shared'
            WHERE g.destination_kind='git' AND s.destination_failure IS NULL AND g.destination_failure IS NOT 'verify_archive'
            AND NOT EXISTS(SELECT 1 FROM withdrawn WHERE withdrawn_archive_id=g.destination_archive_id) LIMIT 256") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let rows = match stmt.query_map([], |r| r.get(0)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut ids = Vec::new();
        for row in rows {
            let id = match row {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            ids.push(id);
        }
        Ok(ids)
    }

    /// Key state is borrowed only by the worker and discarded at the end of a single transfer.
    pub fn mirror(&self, id: Uuid) -> Result<Mirror, Error> {
        let (scope, role) = match archive::access(&self.conn, id, self.account) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let row=match self.conn.query_row("SELECT destination_uri,destination_position,mirror_head_commit,archive_checkpoint
            FROM destination JOIN archive ON archive_id=destination_archive_id
            LEFT JOIN mirror_head ON mirror_head_archive_id=archive_id
            WHERE destination_archive_id=?1 AND destination_kind='git' AND archive_kind<>'shared'
            AND NOT EXISTS(SELECT 1 FROM withdrawn WHERE withdrawn_archive_id=?1)
            AND NOT EXISTS(SELECT 1 FROM destination s WHERE s.destination_archive_id=?1 AND s.destination_kind='service'
                AND s.destination_failure IS NOT NULL)
            AND NOT EXISTS(SELECT 1 FROM connection WHERE connection_error IS NOT NULL AND connection_error NOT IN ('offline','connection_failed'))",
            [id],|r|<(String,i64,Option<String>,[u8;32])>::try_from(r)).optional() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let (remote, after, parent, pin) = match row {
            Some(value) if role == Role::Owner => value,
            _ => return Err(Domain::Denied.into()),
        };
        let roster = match keys::roster(&self.conn, scope) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let actual = match roster.pin() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if pin != actual
            || roster
                .roster
                .members
                .iter()
                .any(|m| m.account != self.account || m.role != Role::Owner)
        {
            return Err(Domain::Denied.into());
        }
        let key = match keys::secret(&self.conn, scope) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let branch = format!(
            "sillok-v2-{}",
            data_encoding::HEXLOWER.encode(&blake3::derive_key("sillok git branch v2", &pin)[..16])
        );
        let cache = files::parent(self.path()).join(format!(".sillok-{}-{branch}", self.profile()));
        let context = Context {
            roster,
            account: self.account,
            key,
            parent,
            after,
        };
        Ok(Mirror {
            remote,
            branch,
            cache,
            context,
        })
    }
}
