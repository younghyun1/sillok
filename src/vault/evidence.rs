//! Indexed occurrence evidence. Each member gets a separate anchor and goal counter.

use super::ledger;
use crate::error::SillokError as Error;
use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, params};
use sillok_core::{
    Error as Domain,
    action::{Action, MAX_ACTIONS},
    schedule::{
        clock::millis,
        slot::{Anchor, SlotKey},
    },
    task::Change,
};
use uuid::Uuid;

/// Scoped database identity with a non-null discriminator for shared slots.
#[derive(Copy, Clone)]
pub(crate) struct Series {
    pub archive: Uuid,
    pub revision: Uuid,
    pub member: Uuid,
}

impl Series {
    /// Nil is reserved for common slots and cannot be a principal.
    pub fn new(archive: Uuid, revision: Uuid, member: Option<Uuid>) -> Self {
        let member = match member {
            Some(value) => value,
            None => Uuid::nil(),
        };
        Self {
            archive,
            revision,
            member,
        }
    }

    /// One index lookup for either the last terminal action or a named predecessor.
    pub fn anchor(self, conn: &Connection, id: Option<Uuid>) -> Result<Option<Anchor>, Error> {
        let mut stmt=match conn.prepare_cached("SELECT ledger_body,outcome_depth FROM outcome JOIN ledger ON ledger_archive_id=outcome_archive_id AND ledger_id=outcome_id
            WHERE outcome_archive_id=?1 AND outcome_revision=?2 AND outcome_member=?3 AND outcome_winner=1 AND outcome_closed=1
            AND (?4 IS NULL OR outcome_id=?4) ORDER BY outcome_depth DESC,outcome_id DESC LIMIT 1"){
            Ok(value)=>value,Err(error)=>return Err(error.into())
        };
        let mut rows = match stmt.query(params![self.archive, self.revision, self.member, id]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let next = match rows.next() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let row = match next {
            Some(r) => r,
            None => return self.baseline(conn, id),
        };
        let bytes: Vec<u8> = match row.get(0) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let closed = match row.get(1) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let previous = match action(&bytes) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(previous.anchor(closed))
    }

    /// Resume a completion-relative series without importing any check-in history.
    fn baseline(self, conn: &Connection, id: Option<Uuid>) -> Result<Option<Anchor>, Error> {
        if !self.member.is_nil() {
            return match id {
                Some(_) => Err(Domain::Conflict.into()),
                None => Ok(None),
            };
        }
        let raw=match conn.query_row("SELECT baseline_anchor_body FROM baseline_anchor WHERE baseline_anchor_archive_id=?1
            AND baseline_anchor_revision=?2 AND (?3 IS NULL OR baseline_anchor_action=?3)",
            params![self.archive,self.revision,id],|r|r.get::<_,Vec<u8>>(0)).optional() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match raw {
            Some(raw) => {
                let value = match serde_json::from_slice(&raw) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                Ok(Some(value))
            }
            None if id.is_none() => Ok(None),
            _ => Err(Domain::Conflict.into()),
        }
    }

    /// Sum only winning amounts in a bounded window.
    pub fn total(self, conn: &Connection, from: Timestamp, until: Timestamp) -> Result<u64, Error> {
        let value:i64=match conn.query_row("SELECT coalesce(sum(outcome_amount),0)+coalesce((SELECT progress_amount FROM progress WHERE progress_archive_id=?1 AND progress_revision=?2 AND progress_start_ms=?4 AND ?3=zeroblob(16)),0) FROM outcome WHERE outcome_archive_id=?1
            AND outcome_revision=?2 AND outcome_member=?3 AND outcome_due_ms>=?4 AND outcome_due_ms<?5 AND outcome_winner=1",
            params![self.archive,self.revision,self.member,millis(from),millis(until)],|r|r.get(0)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(value as u64)
    }

    /// Load only existing winner bytes for a bounded candidate range.
    pub fn range(
        self,
        conn: &Connection,
        from: Timestamp,
        until: Timestamp,
        limit: usize,
    ) -> Result<Vec<(Action, u64)>, Error> {
        let mut stmt=match conn.prepare_cached("SELECT ledger_body,outcome_amount FROM outcome JOIN ledger ON ledger_archive_id=outcome_archive_id AND ledger_id=outcome_id
            WHERE outcome_archive_id=?1 AND outcome_revision=?2 AND outcome_member=?3 AND outcome_due_ms>=?4 AND outcome_due_ms<?5 AND outcome_winner=1
            ORDER BY outcome_due_ms,outcome_id LIMIT ?6") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut rows = match stmt.query(params![
            self.archive,
            self.revision,
            self.member,
            millis(from),
            millis(until),
            limit as i64 + 1
        ]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut found = Vec::new();
        loop {
            let next = match rows.next() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let r = match next {
                Some(value) => value,
                None => return Ok(found),
            };
            if found.len() == limit {
                return Err(Domain::Limit.into());
            }
            let bytes: Vec<u8> = match r.get(0) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let amount: i64 = match r.get(1) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let entry = match action(&bytes) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            found.push((entry, amount as u64));
        }
    }

    /// An outstanding snooze survives a restart and a later unrelated edit.
    pub fn snooze(self, conn: &Connection, now: Timestamp) -> Result<Option<Action>, Error> {
        let bytes=match conn.query_row("SELECT ledger_body FROM outcome JOIN ledger ON ledger_archive_id=outcome_archive_id AND ledger_id=outcome_id
            WHERE outcome_archive_id=?1 AND outcome_revision=?2 AND outcome_member=?3 AND outcome_winner=1 AND outcome_snoozed_ms>=?4
            ORDER BY outcome_snoozed_ms LIMIT 1",params![self.archive,self.revision,self.member,millis(now)],|r|r.get::<_,Vec<u8>>(0)).optional() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match bytes {
            Some(bytes) => {
                let entry = match action(&bytes) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok(Some(entry))
            }
            None => Ok(None),
        }
    }
}

/// Use canonical serialization of scalars only, scoped by archive and revision in the index.
pub(crate) fn encode(key: &SlotKey) -> Result<Vec<u8>, Error> {
    let value = match serde_json::to_vec(&(key.nominal, key.member)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(value)
}

/// The ledger checks the serialized size before allocation.
pub(crate) fn action(bytes: &[u8]) -> Result<Action, Error> {
    let event = match ledger::decode(bytes) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match event.change {
        Change::Act { action } => Ok(*action),
        _ => Err(Domain::Reference.into()),
    }
}

/// Load a bounded correction chain in one query.
pub(crate) fn actions(conn: &Connection, key: &SlotKey, slot: &[u8]) -> Result<Vec<Action>, Error> {
    let mut stmt=match conn.prepare_cached("SELECT ledger_body FROM outcome JOIN ledger ON ledger_archive_id=outcome_archive_id AND ledger_id=outcome_id
        WHERE outcome_archive_id=?1 AND outcome_revision=?2 AND outcome_slot=?3 LIMIT ?4") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match stmt.query(params![key.archive, key.revision, slot, MAX_ACTIONS as i64]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut entries = Vec::new();
    loop {
        let next = match rows.next() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let row = match next {
            Some(row) => row,
            None => return Ok(entries),
        };
        let bytes: Vec<u8> = match row.get(0) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let value = match action(&bytes) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        entries.push(value);
    }
}
