//! Per-turn activity markers. One empty file per category, independent of tool count.
//!
//! Concurrent hooks create markers idempotently. Stop consumes the markers with unlink,
//! so no hook follows a symlink or opens existing content in a temporary directory.

use super::{classify::Activity, error::Error};
use std::{
    fs::{self, File},
    io::{self, ErrorKind},
    path::{Path, PathBuf},
};

/// Names and reminder text must be constants. File paths and commands never reach disk.
const KINDS: &[(&str, &str)] = &[
    ("push", "git push"),
    ("merge", "gh pr merge"),
    ("edit", "file edit"),
    ("change", "other change"),
];

/// Private runtime directories disappear at logout. The fallback only contains empty markers.
pub fn directory() -> PathBuf {
    match std::env::var_os("SILLOK_REMINDER_DIR") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        Some(_) | None => {
            let root = match directories::BaseDirs::new()
                .and_then(|base| base.runtime_dir().map(Path::to_owned))
            {
                Some(path) => path,
                None => std::env::temp_dir(),
            };
            #[cfg(unix)]
            let folder = format!("sillok-turns-{}", rustix::process::geteuid().as_raw());
            #[cfg(windows)]
            let folder = "sillok-turns";
            root.join(folder)
        }
    }
}

/// The filename is a lookup key. Neither the session token nor the work description is stored.
fn key(session: &str) -> blake3::Hash {
    blake3::hash(session.as_bytes())
}

fn marker(directory: &Path, key: &blake3::Hash, kind: &str) -> PathBuf {
    directory.join(format!("sillok-{}.{kind}", key.to_hex()))
}

/// Atomic creation replaces the old check-then-append sequence and cannot grow a ledger.
fn flag(path: &Path) -> Result<(), Error> {
    match File::create_new(path) {
        Ok(file) => {
            drop(file);
            Ok(())
        }
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// A single invocation may both change a file and record the work.
pub fn note(directory: &Path, session: &str, activity: &Activity) -> Result<(), Error> {
    if !activity.record && activity.change.is_none() {
        return Ok(());
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(directory) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match private(directory) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let key = key(session);
    if activity.record {
        match flag(&marker(directory, &key, "record")) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    if let Some(change) = activity.change.as_deref() {
        let kind = match change {
            "git push" => "push",
            "gh pr merge" => "merge",
            label if label.starts_with("edit") => "edit",
            _ => "change",
        };
        match flag(&marker(directory, &key, kind)) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Reject redirected, shared or foreign directories before any writes or removals.
fn private(directory: &Path) -> Result<(), Error> {
    let meta = match fs::symlink_metadata(directory) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !meta.is_dir() {
        return Err(io::Error::from(ErrorKind::NotADirectory).into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != rustix::process::geteuid().as_raw() || meta.mode() & 0o077 != 0 {
            return Err(io::Error::from(ErrorKind::PermissionDenied).into());
        }
    }
    Ok(())
}

#[derive(Debug, Default, PartialEq)]
pub struct Turn {
    changes: Vec<&'static str>,
    recorded: bool,
}

impl Turn {
    /// Never send arbitrary filesystem content to the hook consumer.
    pub fn reminder(&self) -> Option<String> {
        if self.recorded || self.changes.is_empty() {
            return None;
        }
        Some(format!(
            "Sillok recorded no work for this turn ({}). Record completed work, anything still active and any corrections under the relevant objective. Run `sillok status` to find open objectives. If the changes were incidental, finish without recording.",
            self.changes.join(", ")
        ))
    }
}

fn consume(path: &Path) -> Result<bool, Error> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// Any marker for a successful write suppresses this turn's reminder.
pub fn take(directory: &Path, session: &str) -> Result<Turn, Error> {
    match private(directory) {
        Ok(()) => {}
        Err(Error::Io(error)) if error.kind() == ErrorKind::NotFound => return Ok(Turn::default()),
        Err(error) => return Err(error),
    }
    let key = key(session);
    let recorded = match consume(&marker(directory, &key, "record")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut changes = Vec::new();
    for &(kind, label) in KINDS {
        let included = match consume(&marker(directory, &key, kind)) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if included {
            changes.push(label);
        }
    }
    Ok(Turn { changes, recorded })
}

#[cfg(test)]
#[path = "ledger_tests.rs"]
mod tests;
