//! Local review decisions.
use super::{ledger, profile::Vault};
use crate::error::SillokError as Error;
use jiff::Timestamp;
use sillok_core::task::Change;
use uuid::Uuid;
/// Acknowledgement affects the local list only. History remains inspectable.
#[test]
fn acknowledgement_is_local_and_preserves_history() -> Result<(), Error> {
    use sillok_core::{
        client::{Mutation, Ref},
        task::Item,
    };
    use sillok_wire::{box_key::Cost, local::Kit};
    let tmp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let path = tmp.path().join("profile");
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let password = "Conflict review test password";
    match super::migration::enroll(&path, password, &kit, false, Cost::PORTABLE) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let mut vault = match Vault::unlock(&path, password) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let archive = vault.personal();
    let item = Uuid::now_v7();
    let operation = Uuid::now_v7();
    let now = Timestamp::now();
    let change = Change::Save {
        item: Box::new(Item {
            id: item,
            title: "Review text".into(),
            ..Item::default()
        }),
        base: None,
    };
    match vault.commit(
        archive,
        vec![Mutation {
            id: operation,
            change,
        }],
        now,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match ledger::flag(&vault.conn, archive, operation) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let list = match vault.conflicts(None, None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(list.len(), 1);
    assert!(
        list.first()
            .is_some_and(|row| row.proposed.contains("Review text"))
    );
    let other = match vault.conflicts(Some(vault.work()), None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(other.is_empty());
    match vault.acknowledge(archive, operation, now) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let list = match vault.conflicts(None, None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(list.is_empty());
    let history = match vault.history(Ref { archive, item }, None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(history.first().is_some_and(|(_, e)| e.conflict));
    Ok(())
}
