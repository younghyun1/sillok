//! Cancel an obsolete copy only while the old store is demonstrably live.
//! Retain the encrypted stage and authenticated journal for inspection.
use super::{
    conversion,
    credentials::ownership,
    cutover, files,
    migration::{Journal, lock},
};
use crate::{error::SillokError as Error, storage::path::with_suffix};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Authenticate with the original password. If cutover already happened, the
/// safe path is to finish activation and use the separate rollback operation.
pub fn cancel(path: &Path, password: &str) -> Result<PathBuf, Error> {
    let _owner = match ownership(path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let _lock = match lock(path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let source = with_suffix(path, ".upgrade");
    let journal = match files::header::<Journal>(&source) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let _key = match journal.authenticate(password) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let id = journal.header.profile;
    let retained = with_suffix(path, &format!(".canceled-{id}"));
    let stage = with_suffix(path, &format!(".stage-{id}"));
    if !stage.is_file()
        || with_suffix(path, ".keys").exists()
        || (journal.source.is_none() && path.exists())
    {
        return Err(Error::operation(
            "resume_required",
            "finish the migration before restoring a previous version",
        ));
    }
    if journal.source.is_some() {
        let original = match conversion::source(path) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        // Preserve the same identity if a prior attempt already prepared the
        // rollback files. A conflict requires manual resolution, never deletion.
        let link = with_suffix(path, ".legacy");
        let enrollment = with_suffix(path, ".enrollment");
        let keys = with_suffix(&enrollment, ".keys");
        if link.exists() {
            match cutover::same_inode(path, &link) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        if enrollment.exists() {
            let digest = match files::digest(&enrollment) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if Some(digest) != journal.encrypted {
                return Err(Error::operation(
                    "backup_conflict",
                    "a different enrollment copy is present",
                ));
            }
        }
        match cutover::matching_header(&keys, &journal.header) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        #[cfg(windows)]
        drop(original);
        for suffix in [".enrollment", ".enrollment.keys", ".legacy"] {
            let current = with_suffix(path, suffix);
            if current.exists() {
                match retire(&current, &with_suffix(&retained, suffix)) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
            }
        }
        #[cfg(unix)]
        drop(original);
    }
    match retire(&source, &retained) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(retained)
}

/// Retire with no overwrite. A repeated call can finish after a crash between
/// publishing the retained name and detaching the original one.
fn retire(from: &Path, to: &Path) -> Result<(), Error> {
    if to.exists() {
        match cutover::same_inode(from, to) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    } else {
        match fs::hard_link(from, to) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match files::sync_parent(to) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    match fs::remove_file(from) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    files::sync_parent(to)
}
