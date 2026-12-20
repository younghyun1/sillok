//! One fresh content key per membership change, wrapped independently for each remaining device.

use super::{
    keys::{self, Pinned},
    sharing::Change,
};
use crate::{error::SillokError as Error, vault::profile::Vault};
use jiff::SignedDuration;
use rusqlite::params;
use sillok_core::{Error as Domain, policy::History};
use sillok_wire::{
    VERSION,
    box_key::Key,
    device::Device,
    grant::{Grant, Invitation},
    membership::{Roster, Rotation, Signed, digest},
};
use uuid::Uuid;

/// Staging before upload permits recovery after an ambiguous successful POST.
pub struct Prepared {
    removal: bool,
    rotation: Rotation,
    previous: Pinned,
    name: String,
    key: Key,
}

impl Change {
    /// Encrypt the sanitized baseline under the new epoch before signing the roster.
    pub fn sign(self, device: &Device) -> Result<Prepared, Error> {
        let key = match Key::random() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let snapshot = match self.baseline {
            Some(values) => {
                let sealed = match values.seal(self.next, self.account, &key) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                Some(sealed)
            }
            None => None,
        };
        let baseline = match snapshot.as_ref().map(digest).transpose() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let fork = self.next.stream != self.pin.scope.stream;
        let position = if fork { 0 } else { self.pin.cursor.position };
        let roster = Roster {
            version: VERSION,
            scope: self.next,
            owner: device.id,
            parent: Some(self.pin.scope),
            previous: self.pin.pin,
            position,
            changed_ms: self.now.as_millisecond(),
            members: self.members,
            baseline,
        };
        let membership = match Signed::create(roster, device) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let expires = match self.now.checked_add(SignedDuration::from_hours(24 * 7)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let past: Vec<_> = self.past.iter().map(|(epoch, key)| (*epoch, key)).collect();
        let mut grants = Vec::with_capacity(membership.roster.members.len());
        for recipient in &membership.roster.members {
            let address = &recipient.identity;
            let fingerprint = match address.fingerprint() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let history = if fork {
                History::New
            } else if self.full == Some(address.device) {
                History::Full
            } else {
                History::Current
            };
            let invitation = Invitation {
                id: Uuid::now_v7(),
                account: recipient.account,
                device: address.device,
                fingerprint,
                owner: device.id,
                role: recipient.role,
                history,
                previous: self.pin.scope,
                next: self.next,
                expires,
                previous_head: self.pin.pin,
            };
            let old = if history == History::Full {
                past.as_slice()
            } else {
                &[]
            };
            let grant = match Grant::create(invitation, device, address, &key, old) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            grants.push(grant);
        }
        let rotation = Rotation {
            membership,
            grants,
            snapshot,
        };
        match rotation.verify(
            &self.previous,
            self.account,
            self.pin.cursor.position,
            self.now,
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let name = if fork {
            format!("{} (new)", self.name.chars().take(90).collect::<String>())
        } else {
            self.name
        };
        Ok(Prepared {
            removal: self.removal,
            rotation,
            name,
            previous: self.pin,
            key,
        })
    }
}

impl Vault {
    /// Recheck the boundary after the signing worker returns. A new write invalidates the baseline.
    pub fn stage_change(&mut self, prepared: Prepared) -> Result<Rotation, Error> {
        let parent = prepared.previous.scope.archive;
        let next = prepared.rotation.membership.roster.scope;
        let pin = match prepared.rotation.membership.pin() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let tx = match self.conn.transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let prior = match keys::pinned(&tx, parent, self.account) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let queued:bool=match tx.query_row("SELECT EXISTS(SELECT 1 FROM outbox WHERE outbox_archive_id=?1 AND outbox_kind='service')",
            [parent],|r|r.get(0)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if prior != Some(prepared.previous) || (queued && !prepared.removal) {
            return Err(Domain::Conflict.into());
        }
        match tx.execute(
            "DELETE FROM transition WHERE transition_parent_id=?1 AND transition_created_ms<?2",
            params![
                parent,
                jiff::Timestamp::now()
                    .as_millisecond()
                    .saturating_sub(604_800_000)
            ],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let count: i64 = match tx.query_row("SELECT count(*) FROM transition", [], |r| r.get(0)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if count >= 256 {
            return Err(Domain::Limit.into());
        }
        match tx.execute("INSERT INTO transition VALUES(?1,?2,?3,?4,?5,?6)
            ON CONFLICT(transition_id) DO UPDATE SET transition_pin=?3,transition_secret=?4,transition_name=?5,transition_created_ms=?6",
            params![next.archive,parent,pin,prepared.key.expose(),prepared.name,jiff::Timestamp::now().as_millisecond()]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(prepared.rotation)
    }
}
