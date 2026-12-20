//! Read a bounded ordered page from durable intent. Urgency controls wake-up, never dependency order.

use super::keys;
use crate::{
    error::SillokError as Error,
    vault::{archive, ledger, profile::Vault},
};
use jiff::Timestamp;
use rusqlite::{Row, params};
use sillok_core::{
    Error as Domain,
    policy::{Role, Scope},
    task::{Change, Event},
};
use sillok_wire::{PAGE_COUNT, PAGE_LIMIT, box_key::Key, envelope::Envelope};
use uuid::Uuid;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Service,
    Git,
}

impl Route {
    /// SQL destination discriminants are a closed set.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Service => "service",
            Self::Git => "git",
        }
    }
}

/// Database ownership ends before encryption or networking begins.
pub struct Pending {
    pub(super) scope: Scope,
    pub(super) generation: Uuid,
    pub(super) role: Role,
    pub(super) key: Key,
    pub(super) entries: Vec<Entry>,
}

pub(super) enum Entry {
    Fresh(Box<Event>),
    Existing(Envelope),
}

impl Vault {
    /// A large legacy event travels alone. Fetch no following bodies once the byte budget is full.
    pub fn outgoing(&self, id: Uuid, route: Route) -> Result<Option<Pending>, Error> {
        let (scope, role) = match archive::access(&self.conn, id, self.account) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let generation: Uuid = match self.conn.query_row(
            "SELECT destination_generation FROM destination
            WHERE destination_archive_id=?1 AND destination_kind=?2
            AND NOT EXISTS(SELECT 1 FROM withdrawn WHERE withdrawn_archive_id=?1)",
            params![id, route.label()],
            |r| r.get(0),
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut stmt=match self.conn.prepare_cached("SELECT ledger_id,ledger_author_id,ledger_recorded_ms,
            ledger_body,event_json,sealed_data,coalesce(length(sealed_data),length(ledger_body),length(CAST(event_json AS BLOB)))
            FROM outbox JOIN ledger ON ledger_archive_id=outbox_archive_id AND ledger_id=outbox_operation
            LEFT JOIN event ON event_id=ledger_legacy_id
            LEFT JOIN sealed ON sealed_archive_id=outbox_archive_id AND sealed_operation=outbox_operation
            WHERE outbox_archive_id=?1 AND outbox_kind=?2 ORDER BY outbox_sequence LIMIT ?3") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut rows = match stmt.query(params![id, route.label(), PAGE_COUNT as i64]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut entries = Vec::new();
        let mut total: usize = 32_768;
        loop {
            let row = match rows.next() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let Some(row) = row else {
                break;
            };
            let len: u32 = match row.get(6) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            total = total
                .saturating_add((len as usize).saturating_mul(2))
                .saturating_add(1024);
            if total > PAGE_LIMIT && !entries.is_empty() {
                break;
            }
            let entry = match read(row, scope, self.account, self.device.id) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            entries.push(entry);
            if total >= PAGE_LIMIT {
                break;
            }
        }
        drop(rows);
        drop(stmt);
        if entries.is_empty() {
            return Ok(None);
        }
        let key = match keys::secret(&self.conn, scope) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Some(Pending {
            scope,
            role,
            generation,
            key,
            entries,
        }))
    }
}

/// Legacy envelopes retain the exact canonical 1.x bytes and resulting event identity.
fn read(row: &Row<'_>, scope: Scope, actor: Uuid, device: Uuid) -> Result<Entry, Error> {
    let id: Uuid = match row.get(0) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let author: Uuid = match row.get(1) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if author != actor {
        return Err(Domain::Denied.into());
    }
    let sealed: Option<Vec<u8>> = match row.get(5) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if let Some(raw) = sealed {
        let object: Envelope = match serde_json::from_slice(&raw) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if object.header.scope != scope
            || object.header.device != device
            || object.header.operation != id
        {
            return Err(Domain::Denied.into());
        }
        return Ok(Entry::Existing(object));
    }
    let body: Option<Vec<u8>> = match row.get(3) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let event = match body {
        Some(bytes) => {
            let event = match ledger::decode(&bytes) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if event.archive != scope.archive || event.id != id || event.author != author {
                return Err(Domain::Collision.into());
            }
            event
        }
        None => {
            let millis = match row.get(2) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let recorded = match Timestamp::from_millisecond(millis) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let canonical = match row.get(4) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            Event {
                id,
                archive: scope.archive,
                author,
                work: None,
                recorded,
                change: Change::Legacy { canonical },
            }
        }
    };
    Ok(Entry::Fresh(Box::new(event)))
}
