//! Fail closed before the first statement can read or initialize a database.

use crate::{error::SillokError as Error, storage::sqlite::open::BUSY_TIMEOUT};
use data_encoding::HEXLOWER;
use rusqlite::{Connection, OpenFlags, limits::Limit};
use sillok_wire::box_key::Key;
use std::{
    ffi::{c_char, c_int, c_void},
    path::Path,
};
use zeroize::Zeroizing;

/// Spread passive checkpoints over a burst of durable edits. At 4 KiB per page
/// the threshold is about 12 MiB. Leave room for WAL headers, frames and the
/// crossing transaction before trimming a large reusable file on reset.
pub(super) fn start_wal(conn: &Connection) -> Result<(), Error> {
    let mode = match conn.query_row("PRAGMA journal_mode=WAL", [], |row| row.get::<_, String>(0)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if mode != "wal" {
        return Err(Error::operation("vault_wal", "WAL unavailable"));
    }
    match conn.execute_batch("PRAGMA wal_autocheckpoint=3072; PRAGMA journal_size_limit=13631488;")
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// A profile unlock must preserve both the flush guarantee and the checkpoint policy.
#[test]
fn live_wal_preserves_durable_commits() -> Result<(), Error> {
    let (_dir, vault, _) = match super::work_fixtures::fixture() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mode = match vault
        .conn
        .query_row("PRAGMA journal_mode", [], |row| row.get::<_, String>(0))
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(mode, "wal");
    // SQLCipher exposes its page size as text.
    let size = match vault
        .conn
        .query_row("PRAGMA cipher_page_size", [], |row| row.get::<_, String>(0))
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(size, "4096");
    for (sql, expected) in [
        ("PRAGMA synchronous", 2),
        ("PRAGMA wal_autocheckpoint", 3072),
        ("PRAGMA journal_size_limit", 13 * 1024 * 1024),
    ] {
        let value = match vault.conn.query_row(sql, [], |row| row.get::<_, i64>(0)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        assert_eq!(value, expected, "{sql}");
    }
    Ok(())
}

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
    match conn.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL; PRAGMA temp_store=MEMORY; PRAGMA cache_size=-3072; PRAGMA mmap_size=0; PRAGMA secure_delete=ON;") {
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

// The SQLite-only bindings deliberately omit the two SQLCipher entry points.
// Signatures match sqlite3.h in the pinned SQLCipher source.
unsafe extern "C" {
    fn sqlite3_key_v2(
        db: *mut rusqlite::ffi::sqlite3,
        name: *const c_char,
        key: *const c_void,
        len: c_int,
    ) -> c_int;
    fn sqlite3_rekey_v2(
        db: *mut rusqlite::ffi::sqlite3,
        name: *const c_char,
        key: *const c_void,
        len: c_int,
    ) -> c_int;
}

/// Supply a binary key through SQLCipher's API without generating or logging SQL.
pub(super) fn set_key(conn: &Connection, key: &Key, rekey: bool) -> Result<(), Error> {
    // SQLCipher's raw key form avoids a second password derivation on a random key.
    let mut raw = Zeroizing::new(String::with_capacity(67));
    raw.push_str("x'");
    HEXLOWER.encode_append(key.expose(), &mut raw);
    raw.push('\'');
    let len = match c_int::try_from(raw.len()) {
        Ok(value) => value,
        Err(_) => return Err(Error::operation("cipher_key", "invalid key length")),
    };
    let apply = if rekey {
        sqlite3_rekey_v2
    } else {
        sqlite3_key_v2
    };
    // SAFETY: the handle is borrowed only for this synchronous call. SQLCipher
    // consumes exactly len bytes while raw and the static schema name are live.
    let result = unsafe { apply(conn.handle(), c"main".as_ptr(), raw.as_ptr().cast(), len) };
    drop(raw);
    if result != rusqlite::ffi::SQLITE_OK {
        return Err(rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(result), None).into());
    }
    Ok(())
}
