//! Recoverable offline enrollment. Only activate a finished stage.
//! A pending journal always keeps legacy clients and live vaults distinct.

pub use super::abandon::cancel;
use super::{
    attestation, conversion, credentials::ownership, cutover::activate, files,
    inspection::Inspection, staging,
};
use crate::{
    error::SillokError as Error,
    storage::{
        lock::FileLock,
        path::{ensure_parent, with_suffix},
    },
};
use serde::{Deserialize, Serialize};
use sillok_wire::{
    box_key::{Cost, Key},
    local::{Header, Kit},
};
use std::{path::Path, time::Duration};
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Journal {
    pub(super) header: Header,
    pub(super) source: Option<[u8; 32]>,
    pub(super) settings: [u8; 32],
    pub(super) encrypted: Option<String>,
    pub(super) tag: [u8; 32],
}

/// Durable migration boundaries. Progress reports contain counts only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Prepared,
    Copied { table: &'static str, rows: usize },
    Indexed,
    Verified,
    BackedUp,
    Linked,
    Switched,
    Protected,
}

/// Called on the migration thread without opening another handle to the store.
pub type Observer<'a> = dyn FnMut(Progress) -> Result<(), Error> + 'a;

/// The caller must display a dry run and require explicit permission before replacing an existing store.
pub fn enroll(
    path: &Path,
    password: &str,
    kit: &Kit,
    upgrade: bool,
    cost: Cost,
) -> Result<Uuid, Error> {
    enroll_watching(path, password, kit, upgrade, cost, &mut |_| Ok(()))
}

/// Check before generating an offline credential and repeat under both locks before enrollment.
pub(crate) fn preflight(path: &Path, upgrade: bool) -> Result<(), Error> {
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
    if report
        .available_bytes
        .is_some_and(|available| available < report.estimated_bytes)
    {
        return Err(Error::operation(
            "insufficient_space",
            "free space is below the migration estimate",
        ));
    }
    if report.version.is_some() != upgrade {
        return Err(Error::operation(
            "source_changed",
            "review the current store before enrolling",
        ));
    }
    if !upgrade {
        let free = match super::locations::vacant(path, super::locations::Image::Fresh) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if !free {
            return Err(Error::operation(
                "store_sidecars",
                "An existing vault or SQLite journal needs review before enrollment.",
            ));
        }
    }
    if with_suffix(path, ".legacy").exists() {
        return Err(Error::operation(
            "backup_exists",
            "preserve the existing legacy backup in a separate location",
        ));
    }
    Ok(())
}

/// Interruptions after a durable boundary can resume using the original password.
pub fn enroll_watching(
    path: &Path,
    password: &str,
    kit: &Kit,
    upgrade: bool,
    cost: Cost,
    watch: &mut Observer<'_>,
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
    match preflight(path, upgrade) {
        Ok(_) => {}
        Err(error) => return Err(error),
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
    let source = match source_tag(old.as_ref(), &key) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let settings = match attestation::settings(path, &key) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut journal = Journal {
        header,
        source,
        settings,
        encrypted: None,
        tag: [0; 32],
    };
    match staging::prepare(path, &mut journal, old.as_ref(), &key) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match watch(Progress::Prepared) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match staging::finish(path, &mut journal, old.as_ref(), &key, watch) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    drop(key);
    // Reopen with the independent recovery wrapper, without cached SQLite pages.
    match activate(path, &journal, old, &recovered, watch) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(id)
}

/// Resume only an authenticated stage bound to the same source. Never silently retry against new events.
pub fn resume(path: &Path, password: &str) -> Result<Uuid, Error> {
    resume_watching(path, password, &mut |_| Ok(()))
}

/// Recheck a frozen generation before accepting any partial high keys.
pub fn resume_watching(
    path: &Path,
    password: &str,
    watch: &mut Observer<'_>,
) -> Result<Uuid, Error> {
    let _owner = match ownership(path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let _lock = match lock(path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut journal: Journal = match files::header(&with_suffix(path, ".upgrade")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let key = match journal.authenticate(password) {
        Ok(value) => value,
        Err(error) => return Err(error),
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
    if stage.exists() {
        let current = match source_tag(old.as_ref(), &key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if current != journal.source {
            return Err(attestation::changed());
        }
        match journal.check_settings(path, &key) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    match staging::finish(path, &mut journal, old.as_ref(), &key, watch) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match activate(path, &journal, old, &key, watch) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(journal.header.profile)
}

/// Fresh stores have no legacy identity.
fn source_tag(old: Option<&rusqlite::Connection>, key: &Key) -> Result<Option<[u8; 32]>, Error> {
    match old {
        Some(source) => {
            let tag = match attestation::source(source, key) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            Ok(Some(tag))
        }
        None => Ok(None),
    }
}

/// Keep the original lock order across enrollment, cancellation and resume.
pub(super) fn lock(path: &Path) -> Result<FileLock, Error> {
    FileLock::acquire(&with_suffix(path, ".migrate.lock"), Duration::from_secs(10))
}
