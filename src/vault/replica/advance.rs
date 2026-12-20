//! Rekey without widening history. Installation is fenced by the exact final position of the old epoch.

use super::{
    install,
    keys::{self, Pinned},
    withdraw,
};
use crate::{error::SillokError as Error, vault::profile::Vault};
use jiff::Timestamp;
use rusqlite::{OptionalExtension, params};
use sillok_core::{Error as Domain, policy::Role};
use sillok_wire::{
    box_key::Key,
    device::Device,
    directory::{Admission, Head},
    membership::Signed,
};
use uuid::Uuid;
use zeroize::Zeroizing;

/// Decrypt the device packet before entering the writer. All fields are private until authenticated.
pub struct NextEpoch {
    prior: Pinned,
    next: Signed,
    key: Key,
}

impl NextEpoch {
    /// A change of ownership must be signed by the preceding roster's owner.
    pub fn verify(
        prior: Pinned,
        before: &Signed,
        next: Admission,
        account: Uuid,
        device: &Device,
    ) -> Result<Self, Error> {
        let pin = match before.pin() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let doc = &next.membership;
        let roster = &doc.roster;
        let owner = match before.roster.member(next.issuer.account, roster.owner) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if before.roster.scope != prior.scope
            || pin != prior.pin
            || owner.identity != next.issuer.identity
            || roster.scope.stream != prior.scope.stream
            || roster.position != prior.cursor.position
        {
            return Err(Domain::Denied.into());
        }
        let grant = match next.grant {
            Some(value) => value,
            None => return Err(Domain::Denied.into()),
        };
        let key = match grant.rotate(before, doc, next.issuer.account, account, device) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
            prior,
            next: next.membership,
            key,
        })
    }
}

impl Vault {
    /// A concurrent local edit is retained, and checked against the new rights before upload.
    pub fn advance(&mut self, change: NextEpoch, now: Timestamp) -> Result<Pinned, Error> {
        let NextEpoch { prior, next, key } = change;
        let scope = next.roster.scope;
        let id = scope.archive;
        let member = match next.roster.member(self.account, self.device.id) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let pin = match next.pin() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let tx = match self.conn.transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let stored = match keys::pinned(&tx, id, self.account) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if stored != Some(prior) {
            return Err(Domain::Conflict.into());
        }
        let shared: bool = match tx.query_row(
            "SELECT archive_kind='shared' FROM archive WHERE archive_id=?1",
            [id],
            |r| r.get(0),
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if !shared
            && next
                .roster
                .members
                .iter()
                .any(|peer| peer.account != self.account || peer.role != Role::Owner)
        {
            return Err(Domain::Denied.into());
        }
        match install::install(&tx, &next, &key) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match tx.execute(
            "UPDATE archive SET archive_checkpoint=?2,archive_epoch=?3 WHERE archive_id=?1",
            params![id, pin, scope.epoch],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match tx.execute("DELETE FROM transition WHERE transition_id=?1", [id]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        // A fresh epoch uses a disjoint branch. Unpublished old signed work cannot cross this boundary.
        match tx.execute(
            "DELETE FROM mirror_head WHERE mirror_head_archive_id=?1",
            [id],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match tx.execute("UPDATE destination SET destination_position=0 WHERE destination_archive_id=?1 AND destination_kind='git'",[id]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match tx.execute("INSERT OR IGNORE INTO isolated SELECT outbox_archive_id,outbox_operation,'epoch_changed',?2
            FROM outbox JOIN sealed ON sealed_archive_id=outbox_archive_id AND sealed_operation=outbox_operation
            WHERE outbox_archive_id=?1 AND outbox_kind='git'",params![id,now.as_millisecond()]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        if prior.role.allows(sillok_core::policy::Class::Edit)
            && !member.role.allows(sillok_core::policy::Class::Edit)
        {
            match crate::vault::drafts::withdraw(&tx, id) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        let repair = match withdraw::fence(&tx, id, member.role, now, shared) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if repair {
            let session = crate::vault::commit::Session {
                account: self.account,
                work: self.work,
                now,
                local: false,
                epoch: None,
            };
            match super::isolation::rebuild(&tx, id, session) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        } else if prior.role == Role::Viewer && member.role != Role::Viewer {
            match withdraw::enable(&tx, id, self.account, now) {
                Ok(_) => {}
                Err(error) => return Err(error),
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
        Ok(Pinned {
            scope,
            cursor: prior.cursor,
            pin,
            role: member.role,
        })
    }

    /// Restore a creator's new-items cohort after the POST response is lost.
    pub fn cohort(&mut self, head: Head, doc: &Signed) -> Result<bool, Error> {
        let r = &doc.roster;
        let id = r.scope.archive;
        let row = match self
            .conn
            .query_row(
                "SELECT transition_parent_id,transition_secret,transition_name FROM transition
            WHERE transition_id=?1 AND transition_pin=?2",
                params![id, head.pin],
                |row| <(Uuid, Vec<u8>, String)>::try_from(row),
            )
            .optional()
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let Some((prior, raw, name)) = row else {
            return Ok(false);
        };
        let secret = Zeroizing::new(raw);
        let parent = match r.parent {
            Some(value) if value.archive == prior => value,
            _ => return Err(Domain::Denied.into()),
        };
        let pin = match doc.pin() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if !head.accepted
            || head.role != Role::Owner
            || head.scope != r.scope
            || head.pin != pin
            || head.after != 0
            || r.owner != self.device.id
            || r.scope.epoch != 1
            || parent.stream == r.scope.stream
        {
            return Err(Domain::Denied.into());
        }
        let before = match keys::roster(&self.conn, parent) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match doc.successor(&before, self.account, r.position) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let key = match Key::read(&secret) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let tx = match self.conn.transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match tx.execute("INSERT INTO archive(archive_id,archive_name,archive_kind,archive_stream_id,archive_epoch,archive_checkpoint)
            VALUES(?1,?2,'shared',?3,1,?4)",params![id,name,r.scope.stream,pin]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match install::install(&tx, doc, &key) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match keys::connect(&tx, head) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match tx.execute("DELETE FROM transition WHERE transition_id=?1", [id]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(true)
    }
}
