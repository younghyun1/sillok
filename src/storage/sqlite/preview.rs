//! Read previous Work projections without implicitly creating, migrating or synchronizing a profile.

use super::{
    meta::{self, Layout},
    open::BUSY_TIMEOUT,
    schema::{SCHEMA_REV, STORE_VERSION},
};
use crate::{error::SillokError as Error, local::work::enrollment_required};
use rusqlite::{Connection, OpenFlags};
use std::path::Path;

/// A normal read includes any committed WAL tail. Immutable mode would miss those events.
pub(super) fn open(path: &Path) -> Result<Connection, Error> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let conn = match Connection::open_with_flags(path, flags) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match conn.busy_timeout(BUSY_TIMEOUT) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn
        .execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY;")
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let layout = match Layout::read(&conn) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if layout != Layout::Current {
        return Err(enrollment_required());
    }
    let (version, revision) = match meta::read_versions(&conn) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if version.as_deref() != Some(STORE_VERSION) || revision > SCHEMA_REV {
        return Err(Error::datashape(
            "unsupported_datashape",
            "Cannot preview this store version. Run sillok vault inspect.",
        ));
    }
    Ok(conn)
}
