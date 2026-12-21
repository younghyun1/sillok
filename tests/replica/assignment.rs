//! A verified Work-only edit can identify reversed private slots. Never guess from an empty list.
use super::{
    archive::{Result, pin, profile, publish},
    delivery::{edit, upload},
    enrollment::invite,
};
use jiff::Timestamp;
use sillok::{
    local::network::Kind,
    vault::{profile::Vault, replica::verify::Verified},
};
use sillok_core::{client::Ref, policy::History};
use sillok_wire::directory::Head;
use uuid::Uuid;

/// Authenticate the original ciphertext afresh on each attempt, as on retry after a failed page.
fn verified(vault: &Vault, archive: Uuid, bytes: &[u8]) -> Result<Verified> {
    let current = match pin(vault, archive) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let page = match serde_json::from_slice(bytes) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let incoming = match vault.incoming(current, page) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match incoming.verify() {
        Ok(value) => Ok(value),
        Err(error) => Err(error.into()),
    }
}

#[test]
fn reversed_owner_invitations_require_an_unused_work_slot_and_matching_directory() -> Result<()> {
    let temp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut origin = match profile(&temp.path().join("owner"), None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut linked = match profile(&temp.path().join("browser"), Some(origin.account())) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let work = origin.work();
    let personal = origin.personal();
    for id in [personal, work] {
        match publish(&mut origin, id) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let key = Ref {
        archive: work,
        item: Uuid::now_v7(),
    };
    match edit(&mut origin, key, None, "First Work task") {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let bytes = match upload(&mut origin, work) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    for (id, kind) in [(personal, Kind::Work), (work, Kind::Personal)] {
        match invite(&mut origin, &mut linked, id, History::Full, kind) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let other = match pin(&linked, personal) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let head = Head {
        scope: other.scope,
        cursor: other.cursor,
        pin: other.pin,
        role: other.role,
        after: 0,
        since: 1,
        joined: other.scope.epoch,
        accepted: true,
        acknowledged: 0,
        blocked: false,
    };
    let now = Timestamp::now();
    let page = match verified(&linked, work, &bytes) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(linked.receive(page, now).is_err());
    let mut busy = head;
    busy.cursor.position = 1;
    let mut stale = head;
    stale.pin[0] ^= 1;
    let draft = Ref {
        archive: personal,
        item: Uuid::now_v7(),
    };
    for (evidence, pending) in [
        (None, false),
        (Some(&busy), false),
        (Some(&stale), false),
        (Some(&head), true),
    ] {
        if pending {
            match linked.draft(draft, "Pending", now) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        let page = match verified(&linked, work, &bytes) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match linked.receive_browser(page, now, evidence) {
            Err(error) => assert_eq!(error.code(), "work_assignment_conflict"),
            Ok(_) => return Err("moved an occupied or unverified slot".into()),
        }
        assert_eq!((linked.work(), linked.personal()), (personal, work));
    }
    assert!(matches!(linked.resume(draft), Ok(Some(_))));
    match linked.draft(draft, "", now) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let page = match verified(&linked, work, &bytes) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match linked.receive_browser(page, now, Some(&head)) {
        Ok(updated) => assert_eq!(updated.cursor.position, 1),
        Err(error) => return Err(error.into()),
    }
    assert_eq!((linked.work(), linked.personal()), (work, personal));
    assert!(matches!(pin(&linked, personal), Ok(value) if value == other));
    match linked.doctor() {
        Ok(_) => Ok(()),
        Err(error) => Err(error.into()),
    }
}
