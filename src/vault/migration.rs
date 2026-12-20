//! Recoverable offline enrollment. A valid journal always names either a verified
//! staging file or the already switched database. No remote work occurs here.

use super::{
    cipher, conversion,
    credentials::ownership,
    cutover::{activate, source_id},
    files,
    inspection::Inspection,
    schema,
};
use crate::{
    error::SillokError as Error,
    storage::{
        lock::FileLock,
        path::{ensure_parent, with_suffix},
    },
};
use rusqlite::TransactionBehavior;
use serde::{Deserialize, Serialize};
use sillok_wire::{
    box_key::{Cost, Key},
    local::{Header, Kit},
};
use std::{path::Path, time::Duration};
use tempfile::NamedTempFile;
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Journal {
    pub(super) header: Header,
    pub(super) source: Option<String>,
    pub(super) encrypted: String,
}

/// The caller must display a dry run and require explicit permission before replacing an existing store.
pub fn enroll(
    path: &Path,
    password: &str,
    kit: &Kit,
    upgrade: bool,
    cost: Cost,
) -> Result<Uuid, Error> {
    match ensure_parent(path) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let _owner = match ownership(path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let _lock = match lock(path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if files::enrolled(path) {
        return Err(Error::operation(
            "already_enrolled",
            "unlock or resume the existing vault",
        ));
    }
    let report = match Inspection::read(path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if report.version.is_some() != upgrade {
        return Err(Error::operation(
            "source_changed",
            "review the current store before enrolling",
        ));
    }
    if with_suffix(path, ".legacy").exists() {
        return Err(Error::operation(
            "backup_exists",
            "preserve the existing legacy backup in a separate location",
        ));
    }
    let key = match Key::random() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let id = Uuid::now_v7();
    let header = match Header::create(id, password, kit, &key, cost) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let recovered = match header.recover(kit) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let old = if upgrade {
        let conn = match conversion::source(path) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Some(conn)
    } else {
        None
    };
    let source = match source_id(old.as_ref()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let temp = match NamedTempFile::new_in(files::parent(path)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut conn = match cipher::connect(temp.path(), &key) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let tx = match conn.transaction_with_behavior(TransactionBehavior::Immediate) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match conversion::populate(old.as_ref(), &tx) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match schema::initialize(&tx, path, id) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match tx.commit() {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match cipher::verify(&conn) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    drop(conn);
    // Verify from the independent recovery wrapper, with no cached SQLite pages.
    let restored = match cipher::connect(temp.path(), &recovered) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match schema::verify(&restored, id) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match cipher::verify(&restored) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    drop(restored);
    drop(recovered);
    let encrypted = match files::digest(temp.path()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let journal = Journal {
        header,
        source,
        encrypted,
    };
    let stage = with_suffix(path, &format!(".stage-{id}"));
    match files::publish(temp, &stage, false) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match files::write(&with_suffix(path, ".upgrade"), &journal, false) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match activate(path, &journal, old, &key) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(id)
}

/// Resume only an authenticated stage bound to the same source. Never silently retry against new events.
pub fn resume(path: &Path, password: &str) -> Result<Uuid, Error> {
    let _owner = match ownership(path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let _lock = match lock(path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let journal: Journal = match files::header(&with_suffix(path, ".upgrade")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let key = match journal.header.unlock(password) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let stage = with_suffix(path, &format!(".stage-{}", journal.header.profile));
    let old = if stage.exists() && journal.source.is_some() {
        let conn = match conversion::source(path) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Some(conn)
    } else {
        None
    };
    match activate(path, &journal, old, &key) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(journal.header.profile)
}

/// Hold the same coordination lock as the 0.x importer.
fn lock(path: &Path) -> Result<FileLock, Error> {
    FileLock::acquire(&with_suffix(path, ".migrate.lock"), Duration::from_secs(10))
}
