//! Verify portable recovery without ever launching the original helper.
use super::{migration, profile::Vault};
use crate::error::SillokError as Error;
use jiff::Timestamp;
use sillok_core::{
    client::{Mutation, Ref},
    task::{Change, Item},
};
use sillok_wire::{box_key::Cost, local::Kit};
use std::fs;
use uuid::Uuid;

const PASSWORD: &str = "Synthetic original installation";
const NEXT: &str = "Synthetic replacement installation";

#[test]
fn verify_replace_and_refuse_unsafe_native_backups() -> Result<(), Error> {
    let dir = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let source = dir.path().join("source");
    let backup = dir.path().join("example.sillok");
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let next = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let id = match migration::enroll(&source, PASSWORD, &kit, false, Cost::PORTABLE) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut vault = match Vault::unlock(&source, PASSWORD) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let archive = vault.personal();
    let item = Uuid::now_v7();
    let title = "private moment 475305";
    let change = Change::Save {
        base: None,
        item: Box::new(Item {
            title: title.into(),
            id: item,
            ..Item::default()
        }),
    };
    match vault.commit(
        archive,
        vec![Mutation {
            id: Uuid::now_v7(),
            change,
        }],
        Timestamp::now(),
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let dst = dir.path().join("restored");
    assert!(vault.backup_file(&backup, &next).is_err());
    assert!(!backup.exists());
    match vault.backup_file(&backup, &kit) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    assert!(vault.backup_file(&backup, &kit).is_err());
    match Vault::check_backup(&backup, &kit) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    assert!(Vault::check_backup(&backup, &next).is_err());
    assert!(Vault::restore_file(&dst, &backup, &kit, NEXT, &kit, Cost::PORTABLE).is_err());
    assert!(!dst.exists());
    let broken = dir.path().join("corrupt");
    let mut data = match fs::read(&backup) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    for needle in [title, PASSWORD, "SQLite format 3"] {
        assert!(
            !data
                .windows(needle.len())
                .any(|window| window == needle.as_bytes())
        );
    }
    data.push(0);
    match fs::write(&broken, &data) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    assert!(Vault::check_backup(&broken, &kit).is_err());
    data.pop();
    let Some(last) = data.last_mut() else {
        return Err(super::integrity::invalid());
    };
    *last ^= 1;
    match fs::write(&broken, &data) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    assert!(Vault::restore_file(&dst, &broken, &kit, NEXT, &next, Cost::PORTABLE).is_err());
    assert!(!dst.exists());
    let device = vault.device();
    drop(vault);
    let profile = match Vault::restore_file(&dst, &backup, &kit, NEXT, &next, Cost::PORTABLE) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(profile, id);
    assert!(Vault::restore_file(&dst, &backup, &kit, NEXT, &next, Cost::PORTABLE).is_err());
    assert!(Vault::unlock(&dst, PASSWORD).is_err());
    let copy = match Vault::unlock(&dst, NEXT) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(device, copy.device());
    assert!(copy.header.recover(&kit).is_err());
    assert!(copy.header.recover(&next).is_ok());
    let session = match copy.credentials() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(session.is_none());
    let row = match copy.detail(Ref { archive, item }) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(row.item.title, title);
    copy.doctor()
}

#[test]
fn unlock_finishes_a_restored_database_after_publication() -> Result<(), Error> {
    use super::files;
    use crate::storage::path::with_suffix;
    let dir = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let path = dir.path().join("fresh");
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match migration::enroll(&path, PASSWORD, &kit, false, Cost::PORTABLE) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let keys = with_suffix(&path, ".keys");
    let marker = with_suffix(&path, ".restoring");
    let header = match files::header::<sillok_wire::local::Header>(&keys) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let digest = [1u8; 32];
    let pending = serde_json::json!({"source_digest":digest,"header":header});
    match files::write(&marker, &pending, false) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match fs::remove_file(&keys) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    assert!(files::enrolled(&path));
    assert!(Vault::unlock(&path, NEXT).is_err());
    assert!(marker.exists() && !keys.exists());
    let vault = match Vault::unlock(&path, PASSWORD) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(keys.exists() && !marker.exists());
    vault.doctor()
}
