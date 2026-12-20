//! Journal activation and rollback to an isolated old profile.
use super::{
    cipher, conversion, files, inspection::Inspection, migration::Journal, profile::Vault, schema,
};
use crate::{
    error::SillokError as Error,
    storage::path::{ensure_parent, remove_if_exists, with_suffix},
};
use rusqlite::Connection;
use sillok_wire::{box_key::Key, local::Header};
use std::{fs, path::Path};

/// Bind a restart to the frozen event sequence and archive lineage, including a legacy conversion.
pub(super) fn source_id(old: Option<&Connection>) -> Result<Option<String>, Error> {
    let old = match old {
        Some(value) => value,
        None => return Ok(None),
    };
    let version = match conversion::version(old) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if version == 2 {
        let archive = match crate::legacy::v2_store::read_v2_store(old) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let changes = match crate::legacy::convert::convert(&archive) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut digest = blake3::Hasher::new();
        for event in changes.events {
            digest.update(event.raw.as_bytes());
        }
        return Ok(Some(format!(
            "{}-{}",
            changes.archive_id,
            digest.finalize()
        )));
    }
    let info = match crate::storage::sqlite::meta::read_info(old) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let (count, hash) = match conversion::fingerprint(old) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(Some(format!("{}-{count}-{hash}", info.archive_id)))
}

/// A new key file is never accepted without opening the database and matching its internal identity.
pub(super) fn activate(
    path: &Path,
    journal: &Journal,
    old: Option<Connection>,
    key: &Key,
) -> Result<(), Error> {
    let stage = with_suffix(path, &format!(".stage-{}", journal.header.profile));
    let pending = stage.exists();
    let candidate = if pending { stage.as_path() } else { path };
    let hash = match files::digest(candidate) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if hash != journal.encrypted {
        return Err(Error::datashape(
            "stage_changed",
            "encrypted staging file changed",
        ));
    }
    let conn = match cipher::connect(candidate, key) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match schema::verify(&conn, journal.header.profile) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match cipher::verify(&conn) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    drop(conn);
    if pending {
        let current = match source_id(old.as_ref()) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if current != journal.source || (old.is_none() && path.exists()) {
            return Err(Error::operation(
                "source_changed",
                "a competing writer changed the source",
            ));
        }
        if old.is_some() {
            match preserve(path, &stage, key, journal) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        #[cfg(windows)]
        drop(old);
        // The old inode still has its backup name. A new opener sees only encrypted bytes.
        if journal.source.is_some() {
            match fs::rename(&stage, path) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        } else {
            match fs::hard_link(&stage, path) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            match fs::remove_file(&stage) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        match files::sync_parent(path) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let keys = with_suffix(path, ".keys");
    if keys.exists() {
        let existing: Header = match files::header(&keys) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let a = match serde_json::to_vec(&existing) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let b = match serde_json::to_vec(&journal.header) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if a != b {
            return Err(Error::operation(
                "key_conflict",
                "a different key file is present",
            ));
        }
    } else {
        match files::write(&keys, &journal.header, false) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    match remove_if_exists(&with_suffix(path, ".upgrade")) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    files::sync_parent(path)
}

/// Never duplicate the source plaintext. Keep its original inode and a separately verified encrypted snapshot.
fn preserve(path: &Path, stage: &Path, key: &Key, journal: &Journal) -> Result<(), Error> {
    let original = with_suffix(path, ".legacy");
    let backup = with_suffix(path, ".enrollment");
    if !backup.exists() {
        match files::copy(stage, &backup) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let digest = match files::digest(&backup) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if digest != journal.encrypted {
        return Err(Error::operation(
            "backup_conflict",
            "existing backup differs from the encrypted stage",
        ));
    }
    let copy = match cipher::connect(&backup, key) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match schema::verify(&copy, journal.header.profile) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match cipher::verify(&copy) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    drop(copy);
    let keys = with_suffix(&backup, ".keys");
    if !keys.exists() {
        match files::write(&keys, &journal.header, false) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    if !original.exists() {
        match fs::hard_link(path, &original) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    files::sync_parent(&original)
}

impl Vault {
    /// A lossless 1.x rollback is available only before the first post-upgrade mutation.
    /// Restore to an isolated path without activating the old plaintext remote.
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
        if destination.exists()
            || files::enrolled(destination)
            || with_suffix(destination, ".sync.json").exists()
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
        let report = match Inspection::read(&original) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if report.version == Some(3) {
            let conn = match Connection::open_with_flags(
                &original,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            ) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let a = match conversion::fingerprint(&conn) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let b = match conversion::fingerprint(&self.conn) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if a != b {
                return Err(Error::operation(
                    "original_changed",
                    "original Work bytes no longer match",
                ));
            }
        }
        files::copy(&original, destination)
    }
}
