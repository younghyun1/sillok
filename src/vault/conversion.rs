//! Stream the frozen Work archive into an already keyed, empty target.
//! Never run the source's DDL or interpolate a source-provided table name.

use super::cipher;
use crate::{
    domain::{id::ArchiveId, time::Timestamp},
    error::SillokError as Error,
    legacy::{convert, v2_store},
    storage::sqlite::{
        events,
        meta::{self, Layout, StoreInfo},
        rebuild, schema,
    },
};
use rusqlite::{Connection, OpenFlags, limits::Limit};
use std::path::Path;

/// Select explicit columns to preserve field order and reject mismatched formats.
pub(super) const TABLES: [(&str, &str, &str); 5] = [
    (
        "store_meta",
        "store_meta_key",
        "store_meta_key,store_meta_value",
    ),
    (
        "work_context",
        "work_context_id",
        "work_context_id,work_context_json,work_context_cwd,work_context_git_root,work_context_session",
    ),
    (
        "event",
        "event_seq",
        "event_seq,event_id,event_kind,event_record_id,event_occurred_at_ms,event_recorded_at_ms,event_work_context_id,event_json",
    ),
    (
        "record",
        "record_id",
        "record_id,record_kind,record_parent_record_id,record_status,record_prior_status,record_text,record_purpose,record_note,record_retraction_reason,record_created_at_ms,record_updated_at_ms,record_work_context_id",
    ),
    (
        "record_tag",
        "record_tag_record_id,record_tag_text",
        "record_tag_record_id,record_tag_text",
    ),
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

/// Initialize a new store or a compressed pre-1.x archive. Version 3 uses the resumable copy path.
pub(super) fn populate(old: Option<&Connection>, target: &Connection) -> Result<(), Error> {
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
        Some(source) => import_legacy(source, target),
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
