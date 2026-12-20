//! Complete encrypted two-device histories with dropped confirmations and revoked access.

mod replica;
use replica::{
    archive::{Result, pin, profile, publish},
    delivery::{apply, edit, upload},
    enrollment::invite,
};
use sillok::local::network::Kind;
use sillok_core::{client::Ref, policy::History};
use sillok_wire::{PAGE_LIMIT, download::Download, transfer::Range};
use uuid::Uuid;

/// Deleted or superseded content must not leak across a current-items snapshot.
#[test]
fn current_grants_only_visible_state_and_rejects_withdrawn_edits() -> Result<()> {
    let dir = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut a = match profile(&dir.path().join("a.db"), None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut b = match profile(&dir.path().join("b.db"), None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let archive = match a.add_archive("Shared", true) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match publish(&mut a, archive) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let key = Ref {
        archive,
        item: Uuid::now_v7(),
    };
    let v1 = match edit(&mut a, key, None, "Previous title") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let v2 = match edit(&mut a, key, Some(v1), "Visible title") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let before = match pin(&a, archive) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut previous = match upload(&mut a, archive) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    // The two-event page still has a valid proof when padded. Enforce the received byte count.
    let range = Range {
        generation: before.cursor.generation,
        after: before.cursor.position,
        through: Some(before.cursor.position + 2),
    };
    let initial = previous.len();
    previous.resize(PAGE_LIMIT, b' ');
    let valid = match Download::decode(&previous, range) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(valid.into_parts().0.entries.len(), 2);
    previous.push(b' ');
    assert!(Download::decode(&previous, range).is_err());
    previous.truncate(initial);
    match invite(&mut a, &mut b, archive, History::Current, Kind::Shared) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let detail = match b.detail(key) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(detail.item.title, "Visible title");
    let history = match b.history(key, None) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(history.iter().all(|(_, e)| e.id != v1));
    let cursor = match pin(&b, archive) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(cursor.cursor.position, 2);
    let stale = match serde_json::from_slice(&previous) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(b.incoming(cursor, stale).is_err());
    let v3 = match edit(&mut a, key, Some(v2), "Shared title") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let latest = match upload(&mut a, archive) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match apply(&mut b, archive, &latest) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let detail = match b.detail(key) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(detail.item.title, "Shared title");
    match edit(&mut b, key, Some(v3), "Disconnected edit") {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let withdrawn = match b.reconcile(&[], jiff::Timestamp::now()) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(withdrawn.contains(&archive));
    assert!(b.detail(key).is_err());
    let private = match b.conflicts(None, None) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let [only] = private.as_slice() else {
        return Err("missing private review".into());
    };
    assert!(only.mine && only.title.is_none() && only.item.is_none());
    assert_eq!(only.name, "Removed list");
    assert!(only.proposed.contains("Disconnected edit"));
    match b.acknowledge(archive, only.operation, jiff::Timestamp::now()) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let remaining = match b.conflicts(None, None) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(remaining.is_empty());
    let c = match b.connections() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(
        c.archives
            .iter()
            .any(|d| d.scope.archive == archive && d.isolated == 1 && d.queued == 0)
    );
    Ok(())
}

/// Full access replays verified prior epochs with the same projection on both devices.
#[test]
fn full_history_can_replace_a_fresh_personal_slot() -> Result<()> {
    let dir = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut a = match profile(&dir.path().join("a.db"), None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut b = match profile(&dir.path().join("b.db"), Some(a.account())) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let archive = a.personal();
    let key = Ref {
        archive,
        item: Uuid::now_v7(),
    };
    let base = match edit(&mut a, key, None, "Private task") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match edit(&mut a, key, Some(base), "Edited task") {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match publish(&mut a, archive) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let page = match upload(&mut a, archive) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match invite(&mut a, &mut b, archive, History::Full, Kind::Personal) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    assert_eq!(b.personal(), archive);
    match apply(&mut b, archive, &page) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let detail = match b.detail(key) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(detail.item.title, "Edited task");
    let history = match b.history(key, None) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(history.len(), 2);
    let destinations = match b.connections() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(destinations.invitations.is_empty());
    assert_ne!(a.work(), b.work());
    Ok(())
}

/// A new-items grant shares a fresh stream, even when older tasks receive later edits.
#[test]
fn new_items_fork_keeps_the_source_private() -> Result<()> {
    let dir = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut a = match profile(&dir.path().join("a.db"), None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut b = match profile(&dir.path().join("b.db"), None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let archive = match a.add_archive("Shared", true) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let original = match publish(&mut a, archive) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let key = Ref {
        archive,
        item: Uuid::now_v7(),
    };
    let first = match edit(&mut a, key, None, "Hidden") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match upload(&mut a, archive) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let fork = match invite(&mut a, &mut b, archive, History::New, Kind::Shared) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_ne!(fork.archive, archive);
    assert_ne!(fork.stream, original.scope.stream);
    match edit(&mut a, key, Some(first), "Still hidden") {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match upload(&mut a, archive) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    assert!(b.detail(key).is_err());
    let new = Ref {
        archive: fork.archive,
        item: Uuid::now_v7(),
    };
    match edit(&mut b, new, None, "Scheduled together") {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let page = match upload(&mut b, fork.archive) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match apply(&mut a, fork.archive, &page) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let detail = match a.detail(new) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(detail.item.title, "Scheduled together");
    Ok(())
}
