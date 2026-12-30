//! Switch the authoritative database while preserving the previous profile.
use super::{
    cipher, files,
    migration::{Journal, Observer, Progress},
    schema,
};
use crate::{
    error::SillokError as Error,
    storage::path::{remove_if_exists, with_suffix},
};
use rusqlite::Connection;
use sillok_wire::{box_key::Key, local::Header};
use std::{fs, path::Path};

/// A new key file is never accepted without opening the database and matching its internal identity.
pub(super) fn activate(
    path: &Path,
    journal: &Journal,
    old: Option<Connection>,
    key: &Key,
    watch: &mut Observer<'_>,
) -> Result<(), Error> {
    let stage = with_suffix(path, &format!(".stage-{}", journal.header.profile));
    let pending = stage.exists();
    let candidate = if pending { stage.as_path() } else { path };
    let hash = match files::digest(candidate) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if Some(hash) != journal.encrypted {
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
    match journal.check_import(&conn, key) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    if pending && journal.source.is_some() {
        let report = match crate::storage::sqlite::doctor::compare(&conn) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if !report.valid() {
            return Err(Error::datashape(
                "projection_mismatch",
                "the original projection differs from its history. Repair the original before upgrading",
            ));
        }
    }
    let (_, device) = match super::credentials::identity(&conn) {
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
    if let Err(error) = super::inbox::prepare(path, journal.header.profile, &device, work) {
        return Err(error);
    }
    drop(device);
    drop(conn);
    let keys = with_suffix(path, ".keys");
    let protected = match matching_header(&keys, &journal.header) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match watch(Progress::Verified) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    if pending {
        match journal.check_settings(path, key) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if old.is_some() {
            match preserve(path, &stage, key, journal) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            match watch(Progress::BackedUp) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            match journal.check_settings(path, key) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        #[cfg(windows)]
        drop(old);
        if journal.source.is_some() {
            match fs::rename(&stage, path) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        } else {
            // App sandboxes may deny hard links even inside the private directory.
            // Both mobile kernels support a single atomic, exclusive rename.
            #[cfg(any(target_os = "android", target_os = "ios"))]
            {
                use rustix::fs::{CWD, RenameFlags, renameat_with};
                match renameat_with(CWD, &stage, CWD, path, RenameFlags::NOREPLACE) {
                    Ok(()) => {}
                    Err(error) => return Err(std::io::Error::from(error).into()),
                }
            }
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            {
                // A crash between link and unlink leaves two names for a verified
                // file. A different file at the destination must never be removed.
                if path.exists() {
                    match same_inode(path, &stage) {
                        Ok(_) => {}
                        Err(error) => return Err(error),
                    }
                } else {
                    match fs::hard_link(&stage, path) {
                        Ok(_) => {}
                        Err(error) => return Err(error.into()),
                    }
                    match files::sync_parent(path) {
                        Ok(_) => {}
                        Err(error) => return Err(error),
                    }
                }
            }
            match watch(Progress::Linked) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            match fs::remove_file(&stage) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        match files::sync_parent(path) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match watch(Progress::Switched) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    if !protected {
        match files::write(&keys, &journal.header, false) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    match watch(Progress::Protected) {
        Ok(_) => {}
        Err(error) => return Err(error),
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
    if Some(digest) != journal.encrypted {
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
    let protected = match matching_header(&keys, &journal.header) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if !protected {
        match files::write(&keys, &journal.header, false) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    if original.exists() {
        match same_inode(path, &original) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    } else {
        match fs::hard_link(path, &original) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    files::sync_parent(&original)
}

/// Refuse a foreign or stale recovery wrapper before the authoritative switch.
pub(super) fn matching_header(path: &Path, expected: &Header) -> Result<bool, Error> {
    if !path.exists() {
        return Ok(false);
    }
    let meta = match fs::symlink_metadata(path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let header = match files::header::<Header>(path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if !meta.is_file() || &header != expected {
        return Err(Error::operation(
            "key_conflict",
            "a different key file is present",
        ));
    }
    Ok(true)
}

/// Opening a second descriptor on Unix would release the source lock on close.
pub(super) fn same_inode(a: &Path, b: &Path) -> Result<(), Error> {
    let first = match fs::symlink_metadata(a) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let second = match fs::symlink_metadata(b) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    #[cfg(unix)]
    let same = {
        use std::os::unix::fs::MetadataExt;
        first.dev() == second.dev() && first.ino() == second.ino()
    };
    #[cfg(windows)]
    let same = match same_file::is_same_file(a, b) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !first.is_file() || !second.is_file() || !same {
        return Err(Error::operation(
            "backup_conflict",
            "the original and its rollback copy differ",
        ));
    }
    Ok(())
}
