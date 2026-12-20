//! Stream the frozen Work archive into an already keyed, empty target.
//! Never run the source's DDL or interpolate a source-provided table name.

use super::cipher;
use crate::{
    domain::{event::envelope::EventKey, id::ArchiveId, time::Timestamp},
    error::SillokError as Error,
    legacy::{convert, v2_store},
    storage::sqlite::{
        events,
        meta::{self, Layout, StoreInfo},
        rebuild, schema,
    },
};
use rusqlite::{Connection, OpenFlags, limits::Limit, params_from_iter};
use std::path::Path;

/// Select explicit columns to preserve field order and reject mismatched formats.
const TABLES: [(&str, &str); 5] = [
    ("store_meta", "store_meta_key,store_meta_value"),
    (
        "work_context",
        "work_context_id,work_context_json,work_context_cwd,work_context_git_root,work_context_session",
    ),
    (
        "event",
        "event_seq,event_id,event_kind,event_record_id,event_occurred_at_ms,event_recorded_at_ms,event_work_context_id,event_json",
    ),
    (
        "record",
        "record_id,record_kind,record_parent_record_id,record_status,record_prior_status,record_text,record_purpose,record_note,record_retraction_reason,record_created_at_ms,record_updated_at_ms,record_work_context_id",
    ),
    ("record_tag", "record_tag_record_id,record_tag_text"),
];

/// Only permit a previously shipped schema. Refuse to overwrite an unrelated SQLite file.
pub fn version(conn: &Connection) -> Result<u8, Error> {
    let layout = match Layout::read(conn) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match layout {
        Layout::Current => {
            let (version, revision) = match meta::read_versions(conn) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if version.as_deref() == Some("3") && revision <= schema::SCHEMA_REV {
                return Ok(3);
            }
        }
        Layout::Legacy => return Ok(2),
        Layout::Empty => {}
    }
    Err(Error::datashape(
        "unsupported_datashape",
        "unsupported source format",
    ))
}

/// Acquire an exclusive SQLite lock before taking the consistent snapshot, including the WAL.
/// Switching to rollback journaling also prevents old WAL frames following a replaced file.
pub fn source(path: &Path) -> Result<Connection, Error> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let conn = match Connection::open_with_flags(path, flags) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match conn.busy_timeout(std::time::Duration::from_millis(500)) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.set_limit(Limit::SQLITE_LIMIT_LENGTH, 4 * 1024 * 1024) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY; PRAGMA cache_size=-2048; PRAGMA synchronous=FULL;") {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match version(&conn) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match cipher::checkpoint(&conn) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let mode = match conn.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get::<_, String>(0)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if mode != "delete" {
        return Err(Error::Busy("stop all clients before upgrading".into()));
    }
    match conn.execute_batch("PRAGMA locking_mode=EXCLUSIVE; BEGIN EXCLUSIVE; COMMIT;") {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match version(&conn) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(conn)
}

/// Copy data only into the encrypted target with foreign keys initially deferred.
pub fn populate(old: Option<&Connection>, target: &Connection) -> Result<(), Error> {
    match schema::create(target) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match old {
        None => meta::write_info(
            target,
            StoreInfo {
                archive_id: ArchiveId::new_v7(),
                created_at: Timestamp::now(),
            },
        ),
        Some(source) => {
            let version = match version(source) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if version == 2 {
                return import_legacy(source, target);
            }
            for (table, columns) in TABLES {
                match copy_table(source, target, table, columns) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
            }
            let a = match fingerprint(source) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let b = match fingerprint(target) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if a != b {
                return Err(Error::datashape(
                    "event_mismatch",
                    "event copy did not verify",
                ));
            }
            Ok(())
        }
    }
}

/// Use the original decoder for compressed 0.x data, without an intermediate 1.x file.
fn import_legacy(old: &Connection, target: &Connection) -> Result<(), Error> {
    let legacy = match v2_store::read_v2_store(old) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let conversion = match convert::convert(&legacy) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    drop(legacy);
    match meta::write_info(
        target,
        StoreInfo {
            archive_id: conversion.archive_id,
            created_at: conversion.created_at,
        },
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    for event in conversion.events {
        match events::insert(target, &event) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    match rebuild::rebuild(target) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(())
}

/// Hold one row's borrowed data only until the target statement consumes it.
fn copy_table(
    old: &Connection,
    target: &Connection,
    table: &str,
    columns: &str,
) -> Result<(), Error> {
    let names = columns.split(',').count();
    let slots = std::iter::repeat_n("?", names)
        .collect::<Vec<_>>()
        .join(",");
    let mut source = match old.prepare(&format!("SELECT {columns} FROM {table}")) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut insert =
        match target.prepare(&format!("INSERT INTO {table}({columns}) VALUES({slots})")) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
    let mut rows = match source.query([]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    loop {
        let next = match rows.next() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let row = match next {
            Some(row) => row,
            None => break,
        };
        let mut values = Vec::with_capacity(names);
        for column in 0..names {
            let value = match row.get_ref(column) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            values.push(value);
        }
        match insert.execute(params_from_iter(values)) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// Hash unmodified bytes in insertion order with length prefixes. Validate indexed identities.
pub fn fingerprint(conn: &Connection) -> Result<(i64, blake3::Hash), Error> {
    let mut statement = match conn
        .prepare("SELECT event_id,event_recorded_at_ms,event_json FROM event ORDER BY event_seq")
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match statement.query([]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut digest = blake3::Hasher::new();
    let mut count = 0_i64;
    loop {
        let next = match rows.next() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let row = match next {
            Some(row) => row,
            None => break,
        };
        let id: uuid::Uuid = match row.get(0) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let recorded: i64 = match row.get(1) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let raw = match row.get_ref(2) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let bytes = match raw.as_str() {
            Ok(value) => value.as_bytes(),
            Err(_) => return Err(Error::datashape("invalid_event", "non-text event")),
        };
        let key: EventKey = match serde_json::from_slice(bytes) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if key.event_id.as_bytes() != *id.as_bytes() || key.recorded_at.as_millis() != recorded {
            return Err(Error::datashape(
                "invalid_event",
                "inconsistent indexed event",
            ));
        }
        digest.update(&(bytes.len() as u64).to_le_bytes());
        digest.update(bytes);
        count += 1;
    }
    Ok((count, digest.finalize()))
}
