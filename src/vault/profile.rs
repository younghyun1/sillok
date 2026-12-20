//! One owner per unlocked profile. Dropping the owner closes the database before releasing its lock.

use super::{
    cipher,
    credentials::{identity, ownership, read_header},
    files, schema,
};
use crate::{
    error::SillokError as Error,
    storage::{lock::FileLock, path::with_suffix},
};
use rusqlite::Connection;
use sillok_wire::{
    box_key::Key,
    device::Device,
    local::{Header, Kit},
};
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// No debug or serialization for decrypted state.
pub struct Vault {
    pub(crate) conn: Connection,
    pub(crate) device: Device,
    pub(crate) account: Uuid,
    pub(crate) work: Uuid,
    pub(crate) personal: Uuid,
    key: Key,
    header: Header,
    path: PathBuf,
    _lock: FileLock,
}

impl Vault {
    /// Manual unlock is explicit. Callers never read a password from argv.
    pub fn unlock(path: &Path, password: &str) -> Result<Self, Error> {
        let header = match read_header(path) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let key = match header.unlock(password) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Self::open(path, header, key)
    }

    /// An OS credential is a separate wrapping key. Its ciphertext is bound to the current password header.
    pub fn trusted(path: &Path, wrapping: &Key) -> Result<Self, Error> {
        let header = match read_header(path) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let context = match serde_json::to_vec(&("sillok-device-unlock-v1", &header)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let sealed = match files::header(&with_suffix(path, ".trusted")) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let bytes = match wrapping.open(&context, &sealed) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let key = match Key::read(&bytes) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        drop(bytes);
        Self::open(path, header, key)
    }

    /// Keep the OS key out of the vault and the database key out of the OS credential store.
    pub fn remember(&self, wrapping: &Key) -> Result<(), Error> {
        let context = match serde_json::to_vec(&("sillok-device-unlock-v1", &self.header)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let sealed = match wrapping.seal(&context, self.key.expose()) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        files::write(&with_suffix(&self.path, ".trusted"), &sealed, true)
    }

    /// Recovery rotates the password and kit. Neither old credential can unlock the new wrapper.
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
        let mut vault = match Self::open(path, header, key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let replacement = match Header::create(
            vault.header.profile,
            new_password,
            new_kit,
            &vault.key,
            vault.header.cost,
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match files::write(&with_suffix(path, ".keys"), &replacement, true) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        vault.header = replacement;
        Ok(vault)
    }

    /// A stale key file and a database with the wrong embedded identity both fail closed.
    fn open(path: &Path, header: Header, key: Key) -> Result<Self, Error> {
        let lock = match ownership(path) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut conn = match cipher::connect(path, &key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match super::accelerators::open(&mut conn, header.profile) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let mode =
            match conn.query_row("PRAGMA journal_mode=WAL", [], |row| row.get::<_, String>(0)) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
        if mode != "wal" {
            return Err(Error::operation("vault_wal", "WAL unavailable"));
        }
        let (account, device) = match identity(&conn) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let work = match conn.query_row(
            "SELECT archive_id FROM archive WHERE archive_kind='work'",
            [],
            |row| row.get(0),
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let personal = match conn.query_row(
            "SELECT archive_id FROM archive WHERE archive_kind='personal'",
            [],
            |row| row.get(0),
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
            conn,
            device,
            account,
            work,
            personal,
            key,
            header,
            path: path.to_owned(),
            _lock: lock,
        })
    }

    /// Change only the credential wrapper after recent local authentication.
    pub fn change_password(&mut self, previous: &str, new: &str) -> Result<(), Error> {
        let verified = match self.header.unlock(previous) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut next = match read_header(&self.path) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match next.replace_password(new, &verified) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match files::write(&with_suffix(&self.path, ".keys"), &next, true) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        self.header = next;
        Ok(())
    }

    /// Local route IDs for commands. None are decryption credentials.
    pub fn account(&self) -> Uuid {
        self.account
    }
    pub fn device(&self) -> Uuid {
        self.device.id
    }
    pub fn personal(&self) -> Uuid {
        self.personal
    }
    pub fn work(&self) -> Uuid {
        self.work
    }
    pub fn profile(&self) -> Uuid {
        self.header.profile
    }
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Authorize an additional short-lived Work connection for a CLI handler.
    pub(crate) fn work_store(&self) -> Result<crate::storage::sqlite::open::Store, Error> {
        match super::archive::access(&self.conn, self.work, self.account) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let conn = match cipher::connect(&self.path, &self.key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(crate::storage::sqlite::open::Store::from_vault(
            conn,
            &self.path,
            self.work,
            self.account,
        ))
    }

    /// Reopen the actual backup with the current key before reporting success.
    pub fn backup(&self, target: &Path) -> Result<(), Error> {
        if target.exists() || files::enrolled(target) {
            return Err(Error::operation(
                "backup_exists",
                "choose a new backup path",
            ));
        }
        match cipher::checkpoint(&self.conn) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match files::copy(&self.path, target) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let snapshot = match cipher::connect(target, &self.key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match schema::verify(&snapshot, self.profile()) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match cipher::verify(&snapshot) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        drop(snapshot);
        files::write(&with_suffix(target, ".keys"), &self.header, false)
    }

    /// Database structure, page authentication and replay equality for the original Work log.
    pub fn doctor(&self) -> Result<(), Error> {
        match cipher::verify(&self.conn) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match super::accelerators::verify(&self.conn) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let work = match self.work_store() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let report = match work.doctor() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if !report.valid() {
            return Err(Error::datashape(
                "work_mismatch",
                "Work differs from its event history",
            ));
        }
        Ok(())
    }
}
