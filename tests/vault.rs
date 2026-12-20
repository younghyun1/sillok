//! Direct offline upgrade, rollback and plaintext boundaries.

use sillok::{
    error::SillokError as Error,
    storage::path::with_suffix,
    vault::{inspection::Inspection, migration, profile::Vault},
};
use sillok_wire::{box_key::Cost, local::Kit};
use std::{
    fs,
    path::{Path, PathBuf},
};

const PASSWORD: &str = "a sufficiently long local fixture password";

/// Include every committed WAL frame. The golden files themselves are never opened by SQLite.
fn install(path: &Path, version: &str) -> Result<(), Error> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(version);
    for suffix in ["", "-wal", ".sync.json", ".sync.state.json"] {
        let file = root.join(format!("store.db{suffix}"));
        if file.exists() {
            match fs::copy(file, with_suffix(path, suffix)) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
    Ok(())
}

#[test]
fn encrypted_upgrade_preserves_work_and_blocks_a_lossy_rollback() -> Result<(), Error> {
    let tmp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let path = tmp.path().join("sillok.db");
    match install(&path, "v1_2_0") {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let before = match Inspection::read(&path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(before.version, Some(3));
    assert_eq!(before.events, Some(12));
    assert!(before.has_wal && before.has_legacy_remote);
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let id = match migration::enroll(&path, PASSWORD, &kit, true, Cost::PORTABLE) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(migration::enroll(&path, PASSWORD, &kit, true, Cost::PORTABLE).is_err());
    assert!(Vault::unlock(&path, "incorrect").is_err());
    let copy = tmp.path().join("restored.db");
    for _ in 0..2 {
        let vault = match Vault::unlock(&path, PASSWORD) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(vault.profile(), id);
        let archives = match vault.archives() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(archives.len(), 2);
        let inventory = match vault.security() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let encoded = match serde_json::to_string(&inventory) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        assert!(encoded.contains("SQLCipher 4.") && encoded.contains("64 MiB"));
        assert!(encoded.contains("Local only") && encoded.contains("ML-DSA-87"));
        for excluded in [
            PASSWORD,
            &kit.reveal(),
            &id.to_string(),
            &vault.account().to_string(),
            &vault.device().to_string(),
            "mirror.git",
        ] {
            assert!(!encoded.contains(excluded));
        }
        match vault.doctor() {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let mut vault = match Vault::unlock(&path, PASSWORD) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    use sillok_core::client::{Pane, Query, SearchArea};
    let now = jiff::Timestamp::now();
    let mut find = Query::today(jiff::civil::date(2026, 3, 7), "UTC".into());
    find.pane = Pane::Search;
    find.text = "clean tools".into();
    let live = match vault.page(&find, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(live.items.is_empty());
    find.area = SearchArea::History;
    let old = match vault.page(&find, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(
        old.items.first().map(|row| row.title.as_str()),
        Some("Oil tools")
    );
    find.text = "01a291d0-8d5e-72fb-9a2a-4ef1ad6fc892".into();
    let hidden = match vault.page(&find, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(hidden.items.is_empty());
    match vault.restore_legacy(&copy) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let restored = match Inspection::read(&copy) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(
        (restored.archive, restored.events, restored.records),
        (before.archive, before.events, before.records)
    );
    assert!(!restored.has_legacy_remote);
    match vault.add_archive("PRIVATE_CANARY", true) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    assert!(vault.restore_legacy(&tmp.path().join("lossy.db")).is_err());
    for suffix in [
        "",
        "-wal",
        "-shm",
        ".keys",
        ".enrollment",
        ".enrollment.keys",
    ] {
        let file = with_suffix(&path, suffix);
        if !file.exists() {
            continue;
        }
        let data = match fs::read(file) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        for needle in [
            "SQLite format 3",
            "PRIVATE_CANARY",
            "Pending on laptop",
            "mirror.git",
            PASSWORD,
        ] {
            assert!(
                !data.windows(needle.len()).any(|w| w == needle.as_bytes()),
                "{suffix}"
            );
        }
    }
    let backup = tmp.path().join("snapshot");
    match vault.backup(&backup) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    drop(vault);
    let next = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let recovered = match Vault::recover(&backup, &kit, "a new local password", &next) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match recovered.doctor() {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(())
}

#[test]
fn old_compressed_store_upgrades_without_a_plaintext_intermediate() -> Result<(), Error> {
    let tmp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let path = tmp.path().join("store.db");
    match install(&path, "v0_10") {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match migration::enroll(&path, PASSWORD, &kit, true, Cost::PORTABLE) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let vault = match Vault::unlock(&path, PASSWORD) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match vault.doctor() {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(())
}

#[test]
fn unsupported_or_missing_source_cannot_be_replaced() -> Result<(), Error> {
    let tmp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let path = tmp.path().join("missing");
    let report = match Inspection::read(&path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(report.version, None);
    assert!(!path.exists());
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(migration::enroll(&path, PASSWORD, &kit, true, Cost::PORTABLE).is_err());
    match fs::write(&path, b"unrelated") {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    assert!(migration::enroll(&path, PASSWORD, &kit, true, Cost::PORTABLE).is_err());
    let data = match fs::read(path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(data, b"unrelated");
    Ok(())
}
