//! The ordinary CLI must never infer plaintext consent from the existence of a file.
mod support;
use std::{fs, path::Path, process::Output};
use support::{Sandbox, TestResult, run_with};

fn normal(home: &Sandbox, args: &[&str]) -> Result<Output, Box<dyn std::error::Error>> {
    run_with(
        &home.store,
        home.dir.path(),
        args,
        &[
            ("SILLOK_LEGACY_STORE", "0"),
            ("SILLOK_TZ", "America/Denver"),
        ],
    )
}

#[test]
fn empty_missing_and_foreign_databases_cannot_be_initialized_by_accident() -> TestResult {
    let home = match Sandbox::new() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let read = match normal(&home, &["status"]) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(read.status.success());
    assert!(!home.store.exists());
    let first = match normal(&home, &["note", "private sample"]) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(!first.status.success());
    assert!(!home.store.exists());
    match fs::write(&home.store, b"") {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    for args in [
        &["init"][..],
        &["note", "private sample"],
        &["doctor", "--repair"],
        &["sync", "remote", "set", "old.git"],
    ] {
        let result = match normal(&home, args) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert!(!result.status.success());
        let failure = match serde_json::from_slice::<serde_json::Value>(&result.stderr) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        assert_eq!(failure["error"], "enrollment_required");
    }
    let empty = match normal(&home, &["status"]) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(!empty.status.success());
    let size = match fs::metadata(&home.store) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(size.len(), 0);
    assert!(!home.path("sillok.db.sync.json").exists());

    let foreign = match rusqlite::Connection::open(&home.store) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    // Exercise the same linked provider as the CLI even when creating foreign plaintext data.
    match sillok::vault::cipher::require_cipher(&foreign) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match foreign.execute_batch("CREATE TABLE foreign_data(sample INTEGER);") {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    drop(foreign);
    let before = match fs::read(&home.store) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let denied = match normal(&home, &["query"]) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(!denied.status.success());
    let after = match fs::read(&home.store) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(before, after);
    Ok(())
}

#[test]
fn previous_release_preview_includes_wal_and_stays_read_only() -> TestResult {
    let home = match Sandbox::new() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v1_2_0");
    let old = match fs::read(dir.join("store.db")) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let tail = match fs::read(dir.join("store.db-wal")) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match fs::write(&home.store, &old) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match fs::write(home.path("sillok.db-wal"), &tail) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let expected = match fs::read(dir.join("day.json")) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let output = match normal(&home, &["day", "--date", "2026-03-08"]) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(output.status.success());
    assert_eq!(output.stdout, expected);
    for args in [
        &["note", "new text"][..],
        &["export", "--events"],
        &["sync"],
        &["reset", "--yes"],
    ] {
        let rejected = match normal(&home, args) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert!(!rejected.status.success());
        assert!(rejected.stdout.is_empty());
    }
    let explicit = match normal(&home, &["export", "--events", "--plaintext"]) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(explicit.status.success());
    let events = match fs::read(dir.join("events.jsonl")) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(explicit.stdout, events);
    assert!(String::from_utf8_lossy(&explicit.stderr).contains("plaintext"));
    let original = match fs::read(&home.store) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let wal = match fs::read(home.path("sillok.db-wal")) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(old, original);
    assert_eq!(tail, wal);
    assert!(!home.path("sillok.db.sync.state.json").exists());
    Ok(())
}

/// A successful write to a SQLite scratch filename could silently lose the only recovery credential.
#[test]
fn reject_sidecar_destinations_before_prompting_or_emitting_a_kit() -> TestResult {
    let home = match Sandbox::new() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    for name in [
        "sillok.db",
        "sillok.db.keys",
        "sillok.db.trusted",
        "sillok.db.upgrade",
        "sillok.db.legacy",
        "sillok.db-wal",
        "sillok.db-shm",
        "sillok.db-journal",
    ] {
        let output = match normal(
            &home,
            &["--password-stdin", "vault", "create", "--kit-out", name],
        ) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert!(!output.status.success());
        let error = match serde_json::from_slice::<serde_json::Value>(&output.stderr) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        assert_eq!(error["error"], "kit_path");
        assert!(!home.path(name).exists());
    }
    let journal = home.path("sillok.db-wal");
    match fs::write(&journal, b"previous transaction") {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let output = match normal(
        &home,
        &[
            "--password-stdin",
            "vault",
            "create",
            "--kit-out",
            "offline.kit",
        ],
    ) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let error = match serde_json::from_slice::<serde_json::Value>(&output.stderr) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(error["error"], "store_sidecars");
    assert!(!home.path("offline.kit").exists());
    assert!(!home.store.exists());
    let bytes = match fs::read(journal) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(bytes, b"previous transaction");
    Ok(())
}
