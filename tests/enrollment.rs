//! Interruption and competing writers at durable enrollment boundaries.
use sillok::{
    error::SillokError as Error,
    storage::path::with_suffix,
    vault::{
        inspection::Inspection,
        migration::{self, Progress},
        profile::Vault,
    },
};
use sillok_wire::{box_key::Cost, local::Kit};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

const PASSWORD: &str = "Offline enrollment for a disposable previous release";

/// Copy only the closed fixture and its committed WAL, never a live database.
fn fixture(path: &Path) -> Result<Kit, Error> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v1_2_0/store.db");
    for suffix in ["", "-wal", ".sync.json", ".sync.state.json"] {
        match fs::copy(with_suffix(&root, suffix), with_suffix(path, suffix)) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(kit)
}

/// Simulate storage exhaustion after a successful fsync or transaction.
fn full() -> Result<(), Error> {
    Err(io::Error::from(io::ErrorKind::StorageFull).into())
}

#[test]
fn committed_batches_reopen_at_their_high_key_and_cutover_is_repeatable() -> Result<(), Error> {
    let temp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let path = temp.path().join("old.db");
    let kit = match fixture(&path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let source = match rusqlite::Connection::open(&path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match source.execute_batch(
        "WITH RECURSIVE rows(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM rows WHERE n<4100)
        INSERT INTO store_meta SELECT printf('fixture%04d',n),printf('%04d',n) FROM rows;",
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    drop(source);
    let mut first = false;
    let result = migration::enroll_watching(
        &path,
        PASSWORD,
        &kit,
        true,
        Cost::PORTABLE,
        &mut |progress| {
            if matches!(
                progress,
                Progress::Copied {
                    table: "store_meta",
                    rows: 4096
                }
            ) {
                first = true;
                return full();
            }
            Ok(())
        },
    );
    assert!(result.is_err() && first);
    assert!(migration::resume(&path, "a different enrollment password").is_err());
    let mut copied = 0;
    for point in [
        Progress::Indexed,
        Progress::Verified,
        Progress::BackedUp,
        Progress::Switched,
        Progress::Protected,
    ] {
        let mut stopped = false;
        let result = migration::resume_watching(&path, PASSWORD, &mut |progress| {
            if let Progress::Copied {
                table: "store_meta",
                rows,
            } = progress
            {
                copied += rows;
            }
            if progress == point {
                stopped = true;
                return full();
            }
            Ok(())
        });
        assert!(stopped && result.is_err(), "expected {point:?}");
        assert!(Vault::unlock(&path, PASSWORD).is_err());
        if matches!(point, Progress::Switched | Progress::Protected) {
            assert!(migration::cancel(&path, PASSWORD).is_err());
        }
    }
    assert!((4..100).contains(&copied));
    let id = match migration::resume(&path, PASSWORD) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let vault = match Vault::unlock(&path, PASSWORD) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(vault.profile(), id);
    match vault.doctor() {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let restored = temp.path().join("restored.db");
    match vault.restore_legacy(&restored) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let report = match Inspection::read(&restored) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(report.events, Some(12));
    assert!(!report.has_legacy_remote);
    let expected = match fs::read(with_suffix(&path, ".sync.json")) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let actual = match fs::read(with_suffix(&restored, ".sync.json.disabled")) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(actual, expected);
    Ok(())
}

#[test]
fn new_profile_interrupted_between_link_and_unlink() -> Result<(), Error> {
    let temp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let path = temp.path().join("new.db");
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let result =
        migration::enroll_watching(&path, PASSWORD, &kit, false, Cost::PORTABLE, &mut |point| {
            if point == Progress::Linked {
                return full();
            }
            Ok(())
        });
    assert!(result.is_err() && path.is_file());
    assert!(migration::cancel(&path, PASSWORD).is_err());
    let id = match migration::resume(&path, PASSWORD) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let vault = match Vault::unlock(&path, PASSWORD) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(vault.profile(), id);
    vault.doctor()
}

#[test]
fn changed_source_or_settings_cannot_activate_a_stale_copy() -> Result<(), Error> {
    let temp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let path = temp.path().join("original.db");
    let kit = match fixture(&path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let result =
        migration::enroll_watching(&path, PASSWORD, &kit, true, Cost::PORTABLE, &mut |point| {
            if point == Progress::BackedUp {
                return full();
            }
            Ok(())
        });
    assert!(result.is_err());
    let config = with_suffix(&path, ".sync.json");
    let before = match fs::read(&config) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match fs::write(&config, b"{}") {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    assert!(migration::resume(&path, PASSWORD).is_err());
    match fs::write(&config, before) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let writer = match rusqlite::Connection::open(&path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match writer.execute(
        "INSERT INTO store_meta VALUES('extra','added after interruption')",
        [],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    drop(writer);
    assert!(migration::resume(&path, PASSWORD).is_err());
    assert!(migration::cancel(&path, "wrong password").is_err());
    let archive = match migration::cancel(&path, PASSWORD) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(archive.is_file());
    let report = match Inspection::read(&path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(report.version, Some(3));
    assert_eq!(report.events, Some(12));
    assert!(!report.interrupted);
    match migration::enroll(&path, PASSWORD, &kit, true, Cost::PORTABLE) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(())
}

#[test]
fn active_previous_writer_prevents_switch() -> Result<(), Error> {
    let temp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let path = temp.path().join("busy.db");
    let kit = match fixture(&path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let writer = match rusqlite::Connection::open(&path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match writer
        .execute_batch("BEGIN IMMEDIATE; INSERT INTO store_meta VALUES('writing','pending');")
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    assert!(migration::enroll(&path, PASSWORD, &kit, true, Cost::PORTABLE).is_err());
    assert!(!with_suffix(&path, ".upgrade").exists());
    match writer.execute_batch("COMMIT;") {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    drop(writer);
    let report = match Inspection::read(&path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(report.version, Some(3));
    Ok(())
}
