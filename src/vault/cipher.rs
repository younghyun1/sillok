//! Fail closed before the first statement can read or initialize a database.

use crate::{error::SillokError as Error, storage::sqlite::open::BUSY_TIMEOUT};
use data_encoding::HEXLOWER;
use rusqlite::{Connection, OpenFlags, limits::Limit};
use sillok_wire::box_key::Key;
use std::path::Path;
use zeroize::Zeroizing;

/// Open an existing file. Creation always reserves a private empty file first.
pub fn connect(path: &Path, key: &Key) -> Result<Connection, Error> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let conn = match Connection::open_with_flags(path, flags) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match set_key(&conn, key, false) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match require_cipher(&conn) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match conn.busy_timeout(BUSY_TIMEOUT) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.set_limit(Limit::SQLITE_LIMIT_LENGTH, 4 * 1024 * 1024) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL; PRAGMA temp_store=MEMORY; PRAGMA cache_size=-2048; PRAGMA mmap_size=0; PRAGMA secure_delete=ON;") {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    conn.set_prepared_statement_cache_capacity(32);
    match conn.query_row("SELECT count(*) FROM sqlite_schema", [], |row| {
        row.get::<_, i64>(0)
    }) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(conn)
}

/// Verify the actual linked provider rather than assuming an enabled Cargo feature.
pub fn require_cipher(conn: &Connection) -> Result<String, Error> {
    let version = match conn.query_row("PRAGMA cipher_version", [], |row| row.get::<_, String>(0)) {
        Ok(value) => value,
        Err(_) => {
            return Err(Error::operation(
                "cipher_unavailable",
                "SQLCipher is required",
            ));
        }
    };
    let mut parts = version.split('.');
    let major = parts.next();
    let minor = parts.next().and_then(|value| value.parse::<u16>().ok());
    if major != Some("4") || !matches!(minor, Some(22..)) {
        return Err(Error::operation(
            "cipher_unsupported",
            "a compatible SQLCipher 4.22 or newer is required",
        ));
    }
    Ok(version)
}

/// Reject the first page authentication failure, structural corruption or reference mismatch.
pub fn verify(conn: &Connection) -> Result<(), Error> {
    match require_cipher(conn) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    for query in ["PRAGMA cipher_integrity_check", "PRAGMA foreign_key_check"] {
        let mut statement = match conn.prepare(query) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut rows = match statement.query([]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let issue = match rows.next() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if issue.is_some() {
            return Err(Error::datashape(
                "vault_integrity",
                "vault integrity check failed",
            ));
        }
    }
    let result = match conn.query_row("PRAGMA integrity_check(1)", [], |row| {
        row.get::<_, String>(0)
    }) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if result != "ok" {
        return Err(Error::datashape(
            "vault_integrity",
            "database integrity check failed",
        ));
    }
    Ok(())
}

/// Force all committed frames into the main database before an offline copy.
pub fn checkpoint(conn: &Connection) -> Result<(), Error> {
    let busy = match conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
        row.get::<_, i64>(0)
    }) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if busy != 0 {
        return Err(Error::Busy("another process is using the vault".into()));
    }
    Ok(())
}

/// Supply a binary key through SQLCipher's API without generating or logging SQL.
pub(super) fn set_key(conn: &Connection, key: &Key, rekey: bool) -> Result<(), Error> {
    // SQLCipher's raw key form avoids a second password derivation on a random key.
    let mut raw = Zeroizing::new(String::with_capacity(67));
    raw.push_str("x'");
    HEXLOWER.encode_append(key.expose(), &mut raw);
    raw.push('\'');
    match conn.key(Some("main"), raw.as_bytes(), rekey) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    drop(raw);
    Ok(())
}
