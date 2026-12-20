//! An explicit read-only inspection never enrolls a profile, modifies settings or contacts a remote.

use super::{conversion, files};
use crate::{error::SillokError as Error, storage::path::with_suffix};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

#[derive(Debug, Serialize, Deserialize)]
pub struct Inspection {
    pub version: Option<u8>,
    pub events: Option<i64>,
    pub records: Option<i64>,
    pub archive: Option<String>,
    pub has_legacy_remote: bool,
    pub has_wal: bool,
    pub interrupted: bool,
    pub estimated_bytes: u64,
}

impl Inspection {
    /// Inspect only the requested path. For encrypted stores expose no unverified metadata.
    pub fn read(path: &Path) -> Result<Self, Error> {
        let main = match size(path) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let wal = match size(&with_suffix(path, "-wal")) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut report = Self {
            version: None,
            events: None,
            records: None,
            archive: None,
            has_legacy_remote: with_suffix(path, ".sync.json").exists(),
            has_wal: wal > 0,
            interrupted: with_suffix(path, ".upgrade").exists(),
            estimated_bytes: main
                .saturating_add(wal)
                .saturating_mul(4)
                .saturating_add(8 * 1024 * 1024),
        };
        if files::enrolled(path) {
            report.version = Some(4);
            return Ok(report);
        }
        if !path.exists() {
            return Ok(report);
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW;
        let conn = match Connection::open_with_flags(path, flags) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match conn.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;") {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let version = match conversion::version(&conn) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        report.version = Some(version);
        let event_query = if version == 2 {
            "SELECT count(*) FROM events"
        } else {
            "SELECT count(*) FROM event"
        };
        let events = match conn.query_row(event_query, [], |row| row.get(0)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        report.events = Some(events);
        if version == 3 {
            let records = match conn.query_row("SELECT count(*) FROM record", [], |row| row.get(0))
            {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            report.records = Some(records);
            let archive = match conn
                .query_row(
                    "SELECT store_meta_value FROM store_meta WHERE store_meta_key='archive_id'",
                    [],
                    |r| r.get(0),
                )
                .optional()
            {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            report.archive = archive;
        }
        Ok(report)
    }
}

/// Distinguish a missing file from a permissions error.
fn size(path: &Path) -> Result<u64, Error> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(meta.len()),
        Ok(_) => Err(Error::invalid(
            "invalid_store_path",
            "expected a regular file",
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(0),
        Err(error) => Err(error.into()),
    }
}
