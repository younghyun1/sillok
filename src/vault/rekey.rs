//! Crash-safe database key rotation. Only a verified private copy ever sees sqlite3_rekey_v2.

use super::{
    cipher, credentials::read_header, files, profile::Vault, replica::status::clear_credentials,
    schema,
};
use crate::{error::SillokError as Error, storage::path::with_suffix};
use serde::{Deserialize, Serialize};
use sillok_wire::{
    box_key::Key,
    local::{Header, Kit},
};
use std::{
    fs::{self, File},
    io::{self, Read},
    path::Path,
};
use tempfile::NamedTempFile;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    before: [u8; 32],
    after: [u8; 32],
    replacement: Header,
}

/// Fingerprint the encrypted first page before either file can acquire a WAL.
/// Authentication still requires both the matching credentials and a valid SQLCipher page.
fn fingerprint(path: &Path) -> Result<[u8; 32], Error> {
    let mut file = match File::open(path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut page = [0; 4096];
    match file.read_exact(&mut page) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(*blake3::hash(&page).as_bytes())
}

pub(super) fn changed() -> Error {
    Error::operation(
        "credentials_changed",
        "credentials changed during unlock, retry",
    )
}

/// A failed persistence call may have completed the rename. Determine which database actually survived.
pub(super) fn select(path: &Path) -> Result<Header, Error> {
    let journal = with_suffix(path, ".key-change");
    let pending = match journal.try_exists() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if pending {
        let change: Change = match files::header(&journal) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let observed = match fingerprint(path) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if observed == change.after && change.after != change.before {
            return Ok(change.replacement);
        }
        if observed != change.before || change.after == change.before {
            return Err(Error::datashape(
                "key_change",
                "database differs from both recovery images",
            ));
        }
    }
    let keys = with_suffix(path, ".keys");
    if !keys.exists() && path.exists() && with_suffix(path, ".restoring").exists() {
        return super::restore::pending(path);
    }
    files::header(&keys)
}

/// Nothing may write to a database while the journal selects a stale header.
pub(super) fn current(path: &Path, header: &Header) -> Result<(), Error> {
    let actual = match read_header(path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if &actual != header {
        return Err(changed());
    }
    Ok(())
}

/// Called under exclusive ownership after authenticating the selected encrypted database.
pub(super) fn finish(path: &Path, header: &Header) -> Result<(), Error> {
    let journal = with_suffix(path, ".key-change");
    let exists = match journal.try_exists() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !exists {
        return Ok(());
    }
    let change: Change = match files::header(&journal) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if &change.replacement == header {
        match files::write(&with_suffix(path, ".keys"), header, true) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match fs::remove_file(with_suffix(path, ".trusted")) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    match fs::remove_file(journal) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    files::sync_parent(path)
}

impl Vault {
    /// Switch the password, recovery kit and database key together. The old backup remains independent.
    pub fn recover(
        path: &Path,
        kit: &Kit,
        new_password: &str,
        new_kit: &Kit,
    ) -> Result<Self, Error> {
        let header = match read_header(path) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let key = match header.recover(kit) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let vault = match Self::open(path, header, key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if vault.header.recover(new_kit).is_ok() {
            return Err(Error::invalid("reuse_kit", "generate a new recovery kit"));
        }
        let key = match Key::random() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let replacement = match Header::create(
            vault.profile(),
            new_password,
            new_kit,
            &key,
            vault.header.cost,
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let staged = match vault.prepare(Some(&key)) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let before = match fingerprint(path) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let after = match fingerprint(staged.path()) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if before == after {
            return Err(Error::operation(
                "rotation_failed",
                "vault key rotation failed",
            ));
        }
        let change = Change {
            before,
            after,
            replacement,
        };
        let Self {
            conn, _lock: lock, ..
        } = vault;
        // Close all SQLite files before replacing the database, retaining exclusive profile ownership.
        drop(conn);
        match files::write(&with_suffix(path, ".key-change"), &change, false) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match files::publish(staged, path, true) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Self::locked(path, change.replacement, key, lock)
    }

    /// Stage beside the live vault, never at the export destination. Remove credentials
    /// and verify the resulting database before it can leave the profile directory.
    pub(super) fn prepare(&self, replacement: Option<&Key>) -> Result<NamedTempFile, Error> {
        match current(&self.path, &self.header) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match cipher::checkpoint(&self.conn) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let mut input = match File::open(&self.path) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut staged = match NamedTempFile::new_in(files::parent(&self.path)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match io::copy(&mut input, &mut staged) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        drop(input);
        match staged.as_file().sync_all() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let mut copy = match cipher::connect(staged.path(), &self.key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match schema::verify(&copy, self.profile()) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let mode = match copy.query_row("PRAGMA journal_mode=DELETE", [], |row| {
            row.get::<_, String>(0)
        }) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if mode != "delete" {
            return Err(Error::Busy("database copy is busy".into()));
        }
        match clear_credentials(&mut copy) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let key = match replacement {
            Some(key) => {
                match cipher::set_key(&copy, key, true) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                key
            }
            None => &self.key,
        };
        drop(copy);
        let checked = match cipher::connect(staged.path(), key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match cipher::verify(&checked) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match schema::verify(&checked, self.profile()) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        drop(checked);
        Ok(staged)
    }
}
#[cfg(test)]
#[path = "rekey_tests.rs"]
mod tests;
