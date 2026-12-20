//! Append and invalidate in one transaction, with no crypto or transport under the write lock.

use crate::error::SillokError as Error;
use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, params};
use sillok_core::{
    schedule::clock::millis,
    task::{Change, Event},
};
use uuid::Uuid;

/// Reject unknown references, preserving any old canonical Work body outside the v2 log.
pub(crate) fn event(conn: &Connection, archive: Uuid, id: Uuid) -> Result<Event, Error> {
    let body = match conn
        .query_row(
            "SELECT ledger_body FROM ledger WHERE ledger_archive_id=?1 AND ledger_id=?2",
            params![archive, id],
            |row| row.get::<_, Vec<u8>>(0),
        )
        .optional()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match body {
        Some(bytes) => decode(&bytes),
        None => Err(sillok_core::Error::Reference.into()),
    }
}

/// No untrusted envelope can increase the event size limit.
pub(crate) fn decode(bytes: &[u8]) -> Result<Event, Error> {
    if bytes.len() > sillok_wire::OBJECT_LIMIT {
        return Err(sillok_core::Error::Limit.into());
    }
    let event = match serde_json::from_slice(bytes) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(event)
}

/// Preserve equal idempotent retries. Colliding bytes are never overwritten.
pub(crate) fn log(conn: &Connection, event: &Event, local: bool) -> Result<bool, Error> {
    let bytes = match serde_json::to_vec(event) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if bytes.len() > 1_200_000 {
        return Err(sillok_core::Error::Limit.into());
    }
    let activity = match &event.change {
        Change::Act { action } => action.at,
        _ => match event.work {
            Some(stamp) => stamp.at,
            None => event.recorded,
        },
    };
    let inserted=match conn.execute("INSERT INTO ledger(ledger_archive_id,ledger_id,ledger_item_id,ledger_author_id,ledger_recorded_ms,ledger_body,ledger_priority,ledger_local,ledger_activity_ms,ledger_label)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10) ON CONFLICT(ledger_archive_id,ledger_id) DO NOTHING",
        params![event.archive,event.id,event.change.item(),event.author,millis(event.recorded),&bytes,event.change.urgent(),local,millis(activity),label(&event.change)]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if inserted == 0 {
        let same = match conn.query_row(
            "SELECT ledger_body IS ?3 FROM ledger WHERE ledger_archive_id=?1 AND ledger_id=?2",
            params![event.archive, event.id, bytes],
            |row| row.get::<_, bool>(0),
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if !same {
            return Err(sillok_core::Error::Collision.into());
        }
    }
    Ok(inserted == 1)
}

/// Record the gap-recovery cursor and one send intent per destination. The hints are disposable.
pub(crate) fn finish(
    conn: &Connection,
    archive: Uuid,
    id: Uuid,
    item: Option<Uuid>,
    at: Timestamp,
    local: bool,
) -> Result<(), Error> {
    if local {
        match conn.execute("INSERT INTO outbox SELECT ledger_archive_id,destination_kind,ledger_id,ledger_priority,ledger_sequence,0
            FROM ledger JOIN destination ON destination_archive_id=ledger_archive_id
            WHERE ledger_archive_id=?1 AND ledger_id=?2",params![archive,id]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    match conn.execute(
        "UPDATE archive SET archive_generation=archive_generation+1 WHERE archive_id=?1",
        [archive],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let generation: i64 = match conn.query_row(
        "UPDATE profile SET profile_generation=profile_generation+1 RETURNING profile_generation",
        [],
        |row| row.get(0),
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match conn.execute(
        "INSERT INTO journal VALUES(?1,?2,?3,?4)",
        params![generation, archive, item, millis(at)],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute(
        "DELETE FROM journal WHERE journal_generation<=?1",
        [generation - 4096],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    if generation.rem_euclid(32) == 0 {
        match super::search_index::flush(conn) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// A competing offline edit remains visible for resolution.
pub(crate) fn flag(conn: &Connection, archive: Uuid, id: Uuid) -> Result<(), Error> {
    match conn.execute(
        "UPDATE ledger SET ledger_conflict=1 WHERE ledger_archive_id=?1 AND ledger_id=?2",
        params![archive, id],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Exact field edit used for display and audit history.
pub(crate) fn label(change: &Change) -> &'static str {
    match change {
        Change::Save { base: None, .. } => "Created",
        Change::Save { .. } => "Edited",
        Change::Trash { .. } => "Moved to Trash",
        Change::Restore { .. } => "Restored",
        Change::Schedule { .. } => "Schedule changed",
        Change::Remind { settings, .. } if settings.enabled => "Reminders on",
        Change::Remind { .. } => "Reminders off",
        Change::Act { action } => match action.outcome {
            sillok_core::action::Outcome::Done { .. } => "Done",
            sillok_core::action::Outcome::Skip => "Skipped",
            sillok_core::action::Outcome::Snooze { .. } => "Snoozed",
            sillok_core::action::Outcome::Undo => "Undone",
        },
        Change::Group { .. } | Change::Ungroup { .. } => "Category changed",
        Change::Filter { .. } | Change::Forget { .. } => "View changed",
        Change::Legacy { .. } => "Work entry",
    }
}
