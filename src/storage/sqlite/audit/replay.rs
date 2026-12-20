//! Merge a sequential edit cursor with the creation forest, yielding one
//! complete record at a time. Bound diagnostics on malformed archives.
use super::{
    events::{self, bytes, invalid},
    graph,
    scratch::Scratch,
};
use crate::{
    domain::{
        event::envelope::EventBody, id::RecordId, record::Record, reducer::rules, time::Timestamp,
    },
    error::SillokError as Error,
    storage::sqlite::rebuild::RebuildSummary,
};
use rusqlite::{Connection, Row};

/// Caller supplies a stable read snapshot, or a write transaction for repair.
pub(in crate::storage::sqlite) fn project(
    source: &Connection,
    mut sink: impl FnMut(Record) -> Result<(), Error>,
) -> Result<RebuildSummary, Error> {
    let mut report = RebuildSummary::default();
    let scratch = match Scratch::create(source) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let db = &scratch.db;
    match events::collect(source, db, &mut report) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match graph::resolve(db, &mut report) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match db.execute_batch("COMMIT;") {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let mut scan = match db.prepare(
        "SELECT node_id,node_parent_id,node_moved_ms,node_birth FROM node ORDER BY node_id",
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut changes = match db
        .prepare("SELECT edit_record_id,edit_body FROM edit ORDER BY edit_record_id,edit_position")
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut nodes = match scan.query([]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut edits = match changes.query([]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut next = match edits.next() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    loop {
        let entry = match nodes.next() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let node = match entry {
            Some(value) => value,
            None => break,
        };
        let mut record = match create(node) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        while let Some(row) = next {
            let id = match row.get::<_, RecordId>(0) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if id > record.id {
                break;
            }
            let event = match parse(row, 1) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if id == record.id {
                rules::apply(&mut record, &event);
            } else {
                missing(&mut report, &event, id);
            }
            let following = match edits.next() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            next = following;
        }
        match sink(record) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    while let Some(row) = next {
        let id = match row.get::<_, RecordId>(0) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let event = match parse(row, 1) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        missing(&mut report, &event, id);
        let following = match edits.next() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        next = following;
    }
    Ok(report)
}

/// The embedded body is always the first creation by event order.
fn create(row: &Row<'_>) -> Result<Record, Error> {
    let event = match parse(row, 3) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut record = match rules::create(&event) {
        Some(value) => value,
        None => return Err(invalid()),
    };
    let parent = match row.get(1) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let moved = match row.get::<_, Option<i64>>(2) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    record.parent = parent;
    if let Some(at) = moved {
        record.updated_at = record.updated_at.max(Timestamp::from_millis(at));
    }
    Ok(record)
}

/// Deserialize without allocating an intermediate string.
fn parse(row: &Row<'_>, index: usize) -> Result<EventBody, Error> {
    let raw = match bytes(row, index) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let body = match serde_json::from_slice(raw) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(body)
}

/// Record an orphan even when it sorted after the last creation.
fn missing(report: &mut RebuildSummary, event: &EventBody, id: RecordId) {
    report.warn(|| format!("event `{}` targets missing record `{id}`", event.event_id));
}
