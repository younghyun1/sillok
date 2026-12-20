//! Keep user-selected outputs distinct from the database, its recovery journal and SQLite files.
use super::files;
use crate::{error::SillokError as Error, storage::path::with_suffix};
use std::{fs, io::ErrorKind, path::Path};

/// Opening a new SQLite file can consume or remove a journal that belonged to an earlier image.
const IMAGE: &[&str] = &[
    "",
    "-wal",
    "-shm",
    "-journal",
    ".keys",
    ".trusted",
    ".key-change",
    ".upgrade",
];
const AUXILIARY: &[&str] = &[
    ".restoring",
    ".owner.lock",
    ".migrate.lock",
    ".legacy",
    ".legacy-wal",
    ".legacy-shm",
    ".legacy-journal",
    ".enrollment",
    ".enrollment.keys",
    ".enrollment-wal",
    ".enrollment-shm",
    ".enrollment-journal",
    ".sync.json",
    ".sync.state.json",
    ".sync.json.tmp",
];

/// The restore operation can continue its own authenticated pending header.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Image {
    Fresh,
    Restoring,
}

/// Reject dangling links too. A permission error cannot establish that a slot is empty.
pub(super) fn vacant(path: &Path, kind: Image) -> Result<bool, Error> {
    let pending = (kind == Image::Fresh).then_some(".restoring");
    for suffix in IMAGE.iter().copied().chain(pending) {
        match fs::symlink_metadata(with_suffix(path, suffix)) {
            Ok(_) => return Ok(false),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(true)
}

/// Refuse to replace an old vault, a plaintext store or an existing sidecar.
pub(crate) fn restorable(path: &Path) -> Result<(), Error> {
    let available = match vacant(path, Image::Restoring) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if available {
        Ok(())
    } else {
        Err(Error::operation(
            "restore_exists",
            "Restore requires an unused profile path.",
        ))
    }
}

/// Compare the actual directories, including symlinked parents and relative aliases.
/// A new destination may use the same filename in an unrelated directory.
#[cfg(unix)]
fn same_directory(a: &Path, b: &Path) -> std::io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let a = match fs::metadata(a) {
        Ok(meta) => meta,
        Err(error) => return Err(error),
    };
    let b = match fs::metadata(b) {
        Ok(meta) => meta,
        Err(error) => return Err(error),
    };
    Ok((a.dev(), a.ino()) == (b.dev(), b.ino()))
}

#[cfg(windows)]
fn same_directory(a: &Path, b: &Path) -> std::io::Result<bool> {
    same_file::is_same_file(a, b)
}

/// Match suffixes even for non-Unicode Unix filenames. Case-insensitive volumes can
/// resolve different spellings to the same sidecar. Temporary stages use a UUID suffix.
fn reserved(store: &Path, target: &Path) -> bool {
    let (Some(base), Some(file)) = (store.file_name(), target.file_name()) else {
        return true;
    };
    let base = base.as_encoded_bytes();
    let file = file.as_encoded_bytes();
    #[cfg(windows)]
    if file.contains(&b':') || matches!(file.last(), Some(b'.' | b' ')) {
        return true;
    }
    let Some((start, suffix)) = file.split_at_checked(base.len()) else {
        return false;
    };
    if !start.eq_ignore_ascii_case(base) {
        return false;
    }
    IMAGE
        .iter()
        .chain(AUXILIARY)
        .any(|candidate| suffix.eq_ignore_ascii_case(candidate.as_bytes()))
        || suffix
            .get(..7)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b".stage-"))
}

/// Run before writing a kit or opening the output. Publication still requires no-clobber semantics.
pub(crate) fn separate(store: &Path, target: &Path, code: &'static str) -> Result<(), Error> {
    if !reserved(store, target) {
        return Ok(());
    }
    let source = files::parent(store);
    let output = files::parent(target);
    if source != output {
        match same_directory(source, output) {
            Ok(false) => return Ok(()),
            Ok(true) => {}
            // A missing parent cannot alias an existing one. File creation still checks both paths.
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        }
    }
    Err(Error::invalid(
        code,
        "Choose a different output path. This name is reserved by the vault or SQLite.",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A different directory may keep a same-named backup.
    #[test]
    fn names_reserved_only_beside_their_store() -> Result<(), Error> {
        let root = match tempfile::tempdir() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let db = root.path().join("work.db");
        let backup = root.path().join("backup");
        match fs::create_dir(&backup) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        for suffix in IMAGE.iter().chain(AUXILIARY) {
            let target = with_suffix(&db, suffix);
            assert!(separate(&db, &target, "backup_path").is_err());
            let target = backup.join("..").join(format!("work.db{suffix}"));
            assert!(separate(&db, &target, "backup_path").is_err());
            match separate(&db, &backup.join(format!("work.db{suffix}")), "backup_path") {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        assert!(separate(&db, &with_suffix(&db, ".stage-sample"), "kit_path").is_err());
        match separate(&db, &with_suffix(&db, ".sillok"), "backup_path") {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn alias_and_dangling_journal_are_not_empty_slots() -> Result<(), Error> {
        let root = match tempfile::tempdir() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let db = root.path().join("vault");
        let alias = root.path().join("link");
        match std::os::unix::fs::symlink(root.path(), &alias) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        assert!(separate(&db, &alias.join("vault-wal"), "kit_path").is_err());
        match std::os::unix::fs::symlink(root.path().join("absent"), with_suffix(&db, "-journal")) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        assert!(matches!(vacant(&db, Image::Fresh), Ok(false)));
        assert!(matches!(vacant(&db, Image::Restoring), Ok(false)));
        Ok(())
    }

    #[test]
    fn only_restoration_can_continue_a_pending_header() -> Result<(), Error> {
        let root = match tempfile::tempdir() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let db = root.path().join("fixture");
        match fs::write(with_suffix(&db, ".restoring"), b"pending") {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        assert!(matches!(vacant(&db, Image::Fresh), Ok(false)));
        assert!(matches!(vacant(&db, Image::Restoring), Ok(true)));
        Ok(())
    }
}
