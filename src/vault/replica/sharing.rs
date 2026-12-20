//! Assemble authority changes from one local snapshot. Signing and key wrapping happen off the writer.

use super::keys::{self, Pinned};
use crate::{error::SillokError as Error, vault::profile::Vault};
use jiff::Timestamp;
use rusqlite::params;
use sillok_core::{
    Error as Domain,
    policy::{History, Role, Scope},
};
use sillok_wire::{
    baseline::Baseline,
    box_key::Key,
    directory::{Address, Contact},
    membership::{DEVICE_LIMIT, Member, Signed},
};
use uuid::Uuid;
use zeroize::Zeroizing;

/// Directory lookup alone is insufficient. Compare the manually approved fingerprint as well.
pub enum Policy {
    Invite {
        contact: Contact,
        fingerprint: String,
        role: Role,
        history: History,
    },
    Access {
        epoch: i64,
        account: Uuid,
        role: Role,
        transfer: bool,
    },
    Remove(Address),
    Rotate,
}

pub struct Change {
    pub(super) pin: Pinned,
    pub(super) previous: Signed,
    pub(super) next: Scope,
    pub(super) account: Uuid,
    pub(super) members: Vec<Member>,
    pub(super) baseline: Option<Baseline>,
    pub(super) past: Vec<(i64, Key)>,
    pub(super) full: Option<Uuid>,
    pub(super) name: String,
    pub(super) now: Timestamp,
}

impl Vault {
    /// A history grant is computed at one previously downloaded, fully published stream position.
    pub fn change(&self, id: Uuid, policy: Policy, now: Timestamp) -> Result<Change, Error> {
        let pin = match self.pin(id) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let pin = match pin {
            Some(value) if value.role == Role::Owner => value,
            _ => return Err(Domain::Denied.into()),
        };
        let (shared,name,pending)=match self.conn.query_row("SELECT archive_kind='shared',archive_name,
            EXISTS(SELECT 1 FROM outbox WHERE outbox_archive_id=?1 AND outbox_kind='service') FROM archive WHERE archive_id=?1",
            [id],|r|<(bool,String,bool)>::try_from(r)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if pending {
            return Err(Domain::Conflict.into());
        }
        let previous = match keys::roster(&self.conn, pin.scope) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let owner = match previous.roster.member(self.account, self.device.id) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if owner.role != Role::Owner || owner.identity != self.device.identity() {
            return Err(Domain::Denied.into());
        }
        let fork = matches!(
            policy,
            Policy::Invite {
                history: History::New,
                ..
            }
        );
        let next = if fork {
            let count: i64 = match self
                .conn
                .query_row("SELECT count(*) FROM archive", [], |r| r.get(0))
            {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if count >= 256 {
                return Err(Domain::Limit.into());
            }
            Scope {
                archive: Uuid::now_v7(),
                stream: Uuid::now_v7(),
                epoch: 1,
            }
        } else {
            let Some(epoch) = pin.scope.epoch.checked_add(1) else {
                return Err(Domain::Limit.into());
            };
            Scope { epoch, ..pin.scope }
        };
        let mut members = if fork {
            vec![Member {
                since: 1,
                after: 0,
                ..owner.clone()
            }]
        } else {
            previous.roster.members.clone()
        };
        let mut full = None;
        let mut baseline = None;
        let mut past = Vec::new();
        match policy {
            Policy::Rotate => {}
            Policy::Access {
                epoch,
                account,
                role,
                transfer,
            } => {
                if !shared || account == self.account || transfer && role != Role::Owner {
                    return Err(Domain::Denied.into());
                }
                if epoch != pin.scope.epoch {
                    return Err(Domain::Conflict.into());
                }
                let mut found = false;
                for peer in &mut members {
                    if transfer && peer.account == self.account {
                        peer.role = Role::Editor;
                    }
                    if peer.account != account {
                        continue;
                    }
                    if (role == Role::Owner && (peer.since != 1 || peer.after != 0))
                        || (peer.role == role && !transfer)
                    {
                        return Err(Domain::Denied.into());
                    }
                    found = true;
                    if peer.role == Role::Viewer {
                        peer.eligible_ms = now.as_millisecond();
                    }
                    peer.role = role;
                }
                if !found {
                    return Err(Domain::Reference.into());
                }
            }
            Policy::Remove(address) => {
                let len = members.len();
                if address.device == self.device.id {
                    return Err(Domain::Denied.into());
                }
                members.retain(|m| {
                    m.account != address.account || m.identity.device != address.device
                });
                if members.len() == len {
                    return Err(Domain::Reference.into());
                }
            }
            Policy::Invite {
                contact,
                fingerprint,
                role,
                history,
            } => {
                let actual = match contact.identity.fingerprint() {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                if actual != fingerprint
                    || role == Role::Owner && history == History::Current
                    || (!shared
                        && (contact.account != self.account
                            || role != Role::Owner
                            || history != History::Full))
                    || members.len() >= DEVICE_LIMIT
                    || members.iter().any(|m| {
                        m.identity.device == contact.identity.device
                            || (m.account == contact.account && m.role != role)
                    })
                {
                    return Err(Domain::Denied.into());
                }
                let (since, after) = match history {
                    History::New => (1, 0),
                    History::Current => {
                        let snapshot = match self.snapshot(id, now) {
                            Ok(value) => value,
                            Err(error) => return Err(error),
                        };
                        baseline = Some(snapshot);
                        (next.epoch, pin.cursor.position)
                    }
                    History::Full => {
                        if owner.since != 1 || pin.scope.epoch > 128 {
                            return Err(Domain::Denied.into());
                        }
                        full = Some(contact.identity.device);
                        let all = match self.past(pin.scope) {
                            Ok(value) => value,
                            Err(error) => return Err(error),
                        };
                        past = all;
                        (1, 0)
                    }
                };
                let eligible_ms = match previous
                    .roster
                    .members
                    .iter()
                    .find(|m| m.account == contact.account)
                {
                    Some(old) if old.role != Role::Viewer || role == Role::Viewer => {
                        old.eligible_ms
                    }
                    _ => now.as_millisecond(),
                };
                members.push(Member {
                    eligible_ms,
                    account: contact.account,
                    identity: contact.identity,
                    role,
                    since,
                    after,
                });
            }
        }
        Ok(Change {
            pin,
            previous,
            next,
            account: self.account,
            members,
            baseline,
            past,
            full,
            name,
            now,
        })
    }

    /// Partial-history devices cannot grant an epoch they do not possess.
    fn past(&self, scope: Scope) -> Result<Vec<(i64, Key)>, Error> {
        let mut stmt=match self.conn.prepare_cached("SELECT archive_key_epoch,archive_key_secret FROM archive_key
            WHERE archive_key_archive_id=?1 AND archive_key_epoch<=?2 ORDER BY archive_key_epoch LIMIT 129") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut rows = match stmt.query(params![scope.archive, scope.epoch]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut out = Vec::new();
        loop {
            let row = match rows.next() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let Some(row) = row else {
                break;
            };
            let (epoch, secret) = match <(i64, Vec<u8>)>::try_from(row) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let secret = Zeroizing::new(secret);
            if epoch != out.len() as i64 + 1 {
                return Err(Domain::Denied.into());
            }
            let key = match Key::read(&secret) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            out.push((epoch, key));
        }
        if out.len() as i64 != scope.epoch {
            return Err(Domain::Denied.into());
        }
        Ok(out)
    }
}
