//! A stale signed envelope or rejected mutation must never become a snapshot.
use super::{
    access::access,
    archive::{Result, profile, publish},
    delivery::{edit, upload},
    enrollment::invite,
    watering::routine,
};
use jiff::Timestamp;
use sillok::{
    local::network::Kind,
    vault::{delivery::Click, replica::outbox::Route},
};
use sillok_core::{
    client::Ref,
    policy::{Assignment, History, Role},
};
use uuid::Uuid;

/// Stage one disconnected change, then make more edits that read that
/// unpublished version. Only the previously accepted baseline may survive.
#[test]
fn a_sealed_edit_and_its_dependents_stay_private() -> Result<()> {
    let tmp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut owner = match profile(&tmp.path().join("first"), None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut guest = match profile(&tmp.path().join("guest"), None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let id = match owner.add_archive("Shared list", true) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match publish(&mut owner, id) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let key = Ref {
        archive: id,
        item: Uuid::now_v7(),
    };
    let old = match edit(&mut owner, key, None, "Original") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match upload(&mut owner, id) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match invite(&mut owner, &mut guest, id, History::Current, Kind::Shared) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let version = match edit(&mut guest, key, Some(old), "Offline change") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let work = match guest.outgoing(id, Route::Service) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Some(work) = work else {
        return Err("no outgoing batch".into());
    };
    let signer = match guest.worker_device() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let request = match work.seal(&signer) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match guest.stage(request, Route::Service) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match edit(&mut guest, key, Some(version), "Dependent edit") {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let slot = match routine(&mut guest, id, Assignment::Anyone) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let now = Timestamp::now();
    let alert = match guest.claim(now) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Some(alert) = alert else {
        return Err("no alarm".into());
    };
    match guest.submitted(alert.handle, Some("synthetic"), now) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match access(&mut owner, &mut guest, id, Role::Participant, false) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let detail = match guest.detail(key) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(detail.item.title, "Original");
    assert_eq!(detail.version, old);
    assert!(
        guest
            .detail(Ref {
                archive: id,
                item: slot.key.series
            })
            .is_err()
    );
    let outgoing = match guest.outgoing(id, Route::Service) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(outgoing.is_none());
    let cancelled = match guest.cancellations() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(
        cancelled
            .iter()
            .any(|v| v.handle == alert.handle && v.platform.as_deref() == Some("synthetic"))
    );
    match guest.withdrawn(alert.handle) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let cancelled = match guest.cancellations() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(cancelled.is_empty());
    assert!(guest.click(alert.handle, Click::Done, now).is_err());
    let reviews = match guest.conflicts(Some(id), None) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(reviews.len(), 5);
    assert!(
        reviews
            .iter()
            .all(|v| v.mine && v.label.starts_with("Unsent"))
    );
    assert!(
        reviews
            .iter()
            .any(|v| v.proposed.contains("Dependent edit"))
    );
    match guest.acknowledge(id, version, now) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match guest.doctor() {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match access(&mut owner, &mut guest, id, Role::Editor, false) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match edit(&mut guest, key, Some(old), "Authorized edit") {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let history = match guest.history(key, None) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(history.len(), 2);
    let reviews = match guest.conflicts(Some(id), None) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(reviews.len(), 4);
    match guest.doctor() {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
