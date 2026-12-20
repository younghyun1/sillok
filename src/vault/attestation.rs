//! Bind encrypted migration checkpoints to the entire source, including sidecars.
//! Read the database through the locked connection. Opening and closing a second
//! handle can drop process-wide POSIX record locks on the original inode.

use super::{
    conversion::{self, TABLES},
    files,
    migration::Journal,
};
use crate::{error::SillokError as Error, storage::path::with_suffix};
use blake3::Hasher;
use rusqlite::{Connection, types::ValueRef};
use sillok_wire::box_key::Key;
use std::path::Path;
use zeroize::Zeroizing;

impl Journal {
    /// The header authenticates the wrapping key. Separately bind the switch
    /// state so a stale stage cannot be substituted for the verified one.
    fn signature(&self, key: &Key) -> Result<blake3::Hash, Error> {
        let subkey = Zeroizing::new(blake3::derive_key(
            "Sillok 2 migration journal v1",
            key.expose(),
        ));
        let mut hash = Hasher::new_keyed(&subkey);
        match serde_json::to_writer(
            &mut hash,
            &(&self.header, self.source, self.settings, &self.encrypted),
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(hash.finalize())
    }

    /// Publish only complete journal frames.
    pub(super) fn publish(&mut self, path: &Path, key: &Key, replace: bool) -> Result<(), Error> {
        let signature = match self.signature(key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        self.tag = signature.into();
        files::write(&with_suffix(path, ".upgrade"), self, replace)
    }

    /// Authenticate before interpreting any paths or accepting a partial copy.
    pub(super) fn authenticate(&self, password: &str) -> Result<Key, Error> {
        let key = match self.header.unlock(password) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let signature = match self.signature(&key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if signature != blake3::Hash::from(self.tag) {
            return Err(Error::operation(
                "journal_corrupt",
                "migration journal authentication failed",
            ));
        }
        Ok(key)
    }

    /// Abort before changing authority if another client changed sync settings.
    pub(super) fn check_settings(&self, path: &Path, key: &Key) -> Result<(), Error> {
        let stamp = match settings(path, key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if self.settings != stamp {
            return Err(changed());
        }
        Ok(())
    }

    /// Make sure the exact settings read by the import match the reviewed source.
    pub(super) fn check_import(&self, conn: &Connection, key: &Key) -> Result<(), Error> {
        let (config, state) = match conn.query_row(
            "SELECT profile_legacy_config,profile_legacy_state FROM profile WHERE profile_id=?",
            [self.header.profile],
            |r| <(Option<Vec<u8>>, Option<Vec<u8>>)>::try_from(r),
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if settings_stamp(key, [config, state]) != self.settings {
            return Err(changed());
        }
        Ok(())
    }
}

/// Error shared by all source comparisons.
pub(super) fn changed() -> Error {
    Error::operation(
        "source_changed",
        "the source changed during migration. Keep the original and restart the upgrade",
    )
}

/// Freeze both legacy settings files, even when the diagnostics file is empty.
pub(super) fn settings(path: &Path, key: &Key) -> Result<[u8; 32], Error> {
    let config = match files::sidecar(path, ".sync.json") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let state = match files::sidecar(path, ".sync.state.json") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(settings_stamp(key, [config, state]))
}

/// Distinguish missing, zero-length and concatenated settings.
fn settings_stamp(key: &Key, files: [Option<Vec<u8>>; 2]) -> [u8; 32] {
    let subkey = Zeroizing::new(blake3::derive_key(
        "Sillok 2 migration settings v1",
        key.expose(),
    ));
    let mut hash = Hasher::new_keyed(&subkey);
    for file in files {
        match file {
            Some(data) => append(&mut hash, 1, &data),
            None => append(&mut hash, 0, &[]),
        }
    }
    hash.finalize().into()
}

/// Hash typed cells in stable primary key order with no retained rows.
pub(super) fn source(conn: &Connection, key: &Key) -> Result<[u8; 32], Error> {
    stamp(conn, &source_key(key))
}

/// This subkey can be retained in the encrypted store to verify rollback even
/// after password or database key changes. It cannot unlock archive data.
pub(super) fn source_key(key: &Key) -> Zeroizing<[u8; 32]> {
    Zeroizing::new(blake3::derive_key(
        "Sillok 2 migration source v1",
        key.expose(),
    ))
}

/// Compare the same canonical metadata, records, tags, events and contexts.
pub(super) fn stamp(conn: &Connection, subkey: &[u8; 32]) -> Result<[u8; 32], Error> {
    let mut hash = Hasher::new_keyed(subkey);
    let version = match conversion::version(conn) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    hash.update(&[version]);
    if version == 2 {
        let archive = match crate::legacy::v2_store::read_v2_store(conn) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let changes = match crate::legacy::convert::convert(&archive) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        hash.update(&changes.archive_id.as_bytes());
        for event in changes.events {
            append(&mut hash, 1, event.raw.as_bytes());
        }
    } else {
        for (table, order, columns) in TABLES {
            append(&mut hash, 255, table.as_bytes());
            let mut statement =
                match conn.prepare(&format!("SELECT {columns} FROM {table} ORDER BY {order}")) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
            let count = statement.column_count();
            let mut rows = match statement.query([]) {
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
                for index in 0..count {
                    let cell = match row.get_ref(index) {
                        Ok(value) => value,
                        Err(error) => return Err(error.into()),
                    };
                    match cell {
                        ValueRef::Null => append(&mut hash, 0, &[]),
                        ValueRef::Integer(n) => append(&mut hash, 1, &n.to_le_bytes()),
                        ValueRef::Real(n) => append(&mut hash, 2, &n.to_le_bytes()),
                        ValueRef::Text(bytes) => append(&mut hash, 3, bytes),
                        ValueRef::Blob(bytes) => append(&mut hash, 4, bytes),
                    }
                }
            }
        }
    }
    Ok(hash.finalize().into())
}

/// Prefix every value independently. No raw row data goes to the journal.
fn append(hash: &mut Hasher, tag: u8, bytes: &[u8]) {
    hash.update(&[tag]);
    hash.update(&(bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}
