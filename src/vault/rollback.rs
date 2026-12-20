//! Restore one verified pre-upgrade snapshot with both sync sidecars disabled.
use super::{attestation, conversion, files, migration::Journal, profile::Vault};
use crate::{
    error::SillokError as Error,
    storage::path::{ensure_parent, with_suffix},
};
use rusqlite::{
    Connection,
    backup::{Backup, StepResult},
    params,
};
use sillok_wire::box_key::Key;
use std::{io::Write, path::Path};
use tempfile::NamedTempFile;
use zeroize::Zeroizing;

/// Keep this witness outside the Work archive so a later rotation or rollback
/// can still identify the original without copying a database unwrapping key.
pub(super) fn remember(conn: &Connection, journal: &Journal, key: &Key) -> Result<(), Error> {
    let stamp = match journal.source {
        Some(stamp) => stamp,
        None => return Ok(()),
    };
    let subkey = attestation::source_key(key);
    match conn.execute_batch(
        "CREATE TABLE rollback_witness (
        rollback_witness_profile_id BLOB PRIMARY KEY CHECK(length(rollback_witness_profile_id)=16),
        rollback_witness_key BLOB NOT NULL CHECK(length(rollback_witness_key)=32),
        rollback_witness_stamp BLOB NOT NULL CHECK(length(rollback_witness_stamp)=32)
    ) STRICT, WITHOUT ROWID;",
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute(
        "INSERT INTO rollback_witness VALUES(?,?,?)",
        params![journal.header.profile, &*subkey, stamp],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

impl Vault {
    /// Refuse to downgrade divergent histories. Never start or configure the
    /// previous client. The user must request plaintext restoration explicitly.
    pub fn restore_legacy(&self, destination: &Path) -> Result<(), Error> {
        let generation = match self.generation() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if generation != 0 {
            return Err(Error::operation(
                "forward_recovery_required",
                "new changes exist, retain both histories and the encrypted outbox",
            ));
        }
        match super::locations::separate(self.path(), destination, "rollback_path") {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if files::enrolled(destination)
            || [
                "",
                "-wal",
                "-shm",
                "-journal",
                ".sync.json",
                ".sync.state.json",
                ".sync.json.disabled",
                ".sync.state.json.disabled",
            ]
            .iter()
            .any(|suffix| with_suffix(destination, suffix).exists())
        {
            return Err(Error::operation(
                "target_exists",
                "choose an unused offline path",
            ));
        }
        match ensure_parent(destination) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let original = with_suffix(self.path(), ".legacy");
        if !original.is_file() {
            return Err(mismatch());
        }
        let source = match conversion::source(&original) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let (key,expected)=match self.conn.query_row("SELECT rollback_witness_key,rollback_witness_stamp FROM rollback_witness WHERE rollback_witness_profile_id=?",
            [self.profile()],|row|<([u8;32],[u8;32])>::try_from(row)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let key = Zeroizing::new(key);
        let stamp = match attestation::stamp(&source, &key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if stamp != expected {
            return Err(mismatch());
        }
        let copy = match NamedTempFile::new_in(files::parent(destination)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut conn = match Connection::open(copy.path()) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let job = match Backup::new(&source, &mut conn) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        loop {
            let result = match job.step(512) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            match result {
                StepResult::Done => break,
                StepResult::More => continue,
                _ => {
                    return Err(Error::Busy(
                        "another client is using the original store".into(),
                    ));
                }
            }
        }
        drop(job);
        drop(source);
        let cloned = match attestation::stamp(&conn, &key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if cloned != expected {
            return Err(mismatch());
        }
        drop(conn);
        let (config, state) = match self.conn.query_row(
            "SELECT profile_legacy_config,profile_legacy_state FROM profile WHERE profile_id=?",
            [self.profile()],
            |row| <(Option<Vec<u8>>, Option<Vec<u8>>)>::try_from(row),
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        for (suffix, data) in [
            (".sync.json.disabled", config),
            (".sync.state.json.disabled", state),
        ] {
            if let Some(data) = data {
                let mut file = match NamedTempFile::new_in(files::parent(destination)) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                match file.write_all(&data) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                match files::publish(file, &with_suffix(destination, suffix), false) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
            }
        }
        files::publish(copy, destination, false)
    }
}

/// Avoid printing sensitive history or paths when a restore check fails.
fn mismatch() -> Error {
    Error::operation("original_changed", "missing or changed pre-upgrade history")
}
