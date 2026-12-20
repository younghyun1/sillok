//! Import the divergent Git history from the last release, with a pinned local object ID.

use sillok::{
    error::SillokError as Error,
    vault::{migration, previous::Source, profile::Vault},
};
use sillok_wire::{box_key::Cost, local::Kit};
use std::{path::Path, process::Command};

fn git(dir: &Path, args: &[&str]) -> Result<String, Error> {
    let output = match Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.net",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=disabled",
        ])
        .args(args)
        .output()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !output.status.success() {
        return Err(Error::operation("fixture", "Git fixture command failed"));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

#[test]
fn preview_apply_and_reimport_leave_remote_unchanged() -> Result<(), Error> {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v1_2_0");
    let dir = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let path = dir.path().join("store.db");
    for file in [
        "store.db",
        "store.db-wal",
        "store.db.sync.json",
        "store.db.sync.state.json",
    ] {
        match std::fs::copy(source.join(file), dir.path().join(file)) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    let remote = dir.path().join("peer");
    match std::fs::create_dir_all(remote.join("old/events")) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match std::fs::copy(
        source.join("remote/old/manifest.json"),
        remote.join("old/manifest.json"),
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let entries = match std::fs::read_dir(source.join("remote/old/events")) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    for file in entries {
        let entry = match file {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match std::fs::copy(
            entry.path(),
            remote.join("old/events").join(entry.file_name()),
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    match git(&remote, &["init", "-q", "-b", "main"]) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match git(&remote, &["add", "-f", "old"]) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match git(&remote, &["commit", "-qm", "Fixture"]) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let commit = match git(&remote, &["rev-parse", "HEAD"]) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let password = "synthetic previous mirror password";
    match migration::enroll(&path, password, &kit, true, Cost::PORTABLE) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let mut vault = match Vault::unlock(&path, password) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let snapshot = || Source {
        repository: &remote,
        revision: &commit,
        directory: "old",
    };
    let report = match vault.previous(snapshot(), false) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(report.added, 1);
    assert!(!report.committed);
    let report = match vault.previous(snapshot(), true) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(report.added, 1);
    assert!(report.committed);
    let report = match vault.previous(snapshot(), true) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(report.added + report.replaced, 0);
    match vault.doctor() {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let observed = match git(&remote, &["rev-parse", "HEAD"]) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(observed, commit);
    Ok(())
}
