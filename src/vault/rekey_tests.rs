//! Recover on both sides of an interrupted rename without trusting stale key files.
use super::{Change, Error, Header, Key, Kit, Vault, files, fingerprint, read_header, with_suffix};
use crate::vault::{cipher, migration};
use sillok_wire::box_key::Cost;
use std::fs;

const OLD: &str = "a long example password before recovery";
const NEW: &str = "a long example password after recovery";

#[test]
fn recovery_replaces_the_sqlcipher_key_and_forgets_sessions() -> Result<(), Error> {
    let dir = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let path = dir.path().join("vault");
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let next = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let wrapping = match Key::random() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match migration::enroll(&path, OLD, &kit, false, Cost::PORTABLE) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let mut owner = match Vault::unlock(&path, OLD) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match owner.remember(&wrapping) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match owner.signing_in("https://example.org", true) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match owner.conn.execute(
        "INSERT INTO credential VALUES('https://example.org',?1,x'01',100)",
        [owner.account()],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    // A two-file backup keeps its password and offline recovery options but no active login.
    let target = dir.path().join("native");
    let orphan = with_suffix(&target, "-wal");
    match fs::write(&orphan, b"orphaned") {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    assert!(owner.backup(&target).is_err());
    assert!(!target.exists());
    match fs::remove_file(&orphan) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    assert!(owner.backup(&with_suffix(&path, ".key-change")).is_err());
    match owner.backup(&target) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let count = |vault: &Vault| {
        vault
            .conn
            .query_row("SELECT count(*) FROM credential", [], |row| {
                row.get::<_, i64>(0)
            })
    };
    let live = match count(&owner) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(live, 1);
    let backup = match Vault::unlock(&target, OLD) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let saved = match count(&backup) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(saved, 0);
    drop(backup);
    assert!(!with_suffix(&target, ".trusted").exists());
    let stale = match read_header(&path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let previous = match stale.recover(&kit) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    drop(owner);
    assert!(Vault::recover(&path, &kit, NEW, &kit).is_err());
    let vault = match Vault::recover(&path, &kit, NEW, &next) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let count = match vault
        .conn
        .query_row("SELECT count(*) FROM credential", [], |row| {
            row.get::<_, i64>(0)
        }) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(count, 0);
    assert!(!with_suffix(&path, ".trusted").exists());
    assert!(!with_suffix(&path, ".key-change").exists());
    assert_eq!(vault.profile(), stale.profile);
    drop(vault);
    assert!(cipher::connect(&path, &previous).is_err());
    assert!(Vault::trusted(&path, &wrapping).is_err());
    assert!(Vault::open(&path, stale, previous).is_err());
    let current = match read_header(&path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(current.recover(&kit).is_err());
    assert!(current.recover(&next).is_ok());
    let reopened = match Vault::unlock(&path, NEW) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    reopened.doctor()
}

#[test]
fn pending_change_selects_the_surviving_image_before_enabling_wal() -> Result<(), Error> {
    let dir = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let path = dir.path().join("vault");
    let journal = with_suffix(&path, ".key-change");
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let next = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match migration::enroll(&path, OLD, &kit, false, Cost::PORTABLE) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    for publish in [false, true] {
        let owner = match Vault::unlock(&path, OLD) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let key = match Key::random() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let replacement = match Header::create(owner.profile(), NEW, &next, &key, Cost::PORTABLE) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let staged = match owner.prepare(Some(&key)) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let before = match fingerprint(&path) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let after = match fingerprint(staged.path()) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        drop(owner);
        match files::write(
            &journal,
            &Change {
                before,
                after,
                replacement,
            },
            false,
        ) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if publish {
            match files::publish(staged, &path, true) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        let header = match read_header(&path) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let chosen = if publish { &next } else { &kit };
        let revoked = if publish { &kit } else { &next };
        assert!(header.recover(revoked).is_err());
        assert!(journal.exists());
        let key = match header.recover(chosen) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let owner = match Vault::open(&path, header, key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert!(!journal.exists());
        let active: Header = match files::header(&with_suffix(&path, ".keys")) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(active, owner.header);
        assert!(fs::metadata(&path).is_ok());
    }
    Ok(())
}
