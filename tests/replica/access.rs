//! Account role changes preserve history boundaries and move signing authority atomically.
use super::{
    archive::{Result, pin, profile, publish},
    delivery::edit,
    enrollment::{invite, parcel},
};
use jiff::Timestamp;
use sillok::{
    local::network::Kind,
    vault::{
        profile::Vault,
        replica::{advance::NextEpoch, sharing::Policy},
    },
};
use sillok_core::{
    client::Ref,
    policy::{History, Role},
};
use uuid::Uuid;

/// Both devices authenticate the rotation with their pre-change owner key.
pub(super) fn access(
    owner: &mut Vault,
    peer: &mut Vault,
    archive: Uuid,
    role: Role,
    transfer: bool,
) -> Result<()> {
    let now = Timestamp::now();
    let prior = match pin(owner, archive) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let before = match owner.roster(prior.scope) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let signer = match owner.worker_device() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let recipient = match peer.worker_device() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let epoch = prior.scope.epoch;
    let change = match owner.change(
        archive,
        Policy::Access {
            epoch,
            account: peer.account(),
            role,
            transfer,
        },
        now,
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let prepared = match change.sign(&signer) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let proposal = match owner.stage_change(prepared) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let body = match serde_json::to_vec(&proposal) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let other_pin = match pin(peer, archive) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let first = match parcel(&body, owner, owner) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let second = match parcel(&body, peer, owner) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let own = match NextEpoch::verify(prior, &before, first, owner.account(), &signer) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let other = match NextEpoch::verify(other_pin, &before, second, peer.account(), &recipient) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let home = match owner.advance(own, now) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let away = match peer.advance(other, now) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(home.pin, away.pin);
    assert_ne!(home.pin, prior.pin);
    assert_eq!(home.role, if transfer { Role::Editor } else { Role::Owner });
    assert_eq!(away.role, role);
    assert!(
        owner
            .change(
                archive,
                Policy::Access {
                    epoch,
                    account: peer.account(),
                    role: Role::Participant,
                    transfer: false
                },
                now
            )
            .is_err()
    );
    Ok(())
}

#[test]
fn transfer_requires_full_keys_and_a_different_account() -> Result<()> {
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
    let archive = match a.add_archive("All history", true) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match publish(&mut a, archive) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match invite(&mut a, &mut b, archive, History::Full, Kind::Shared) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match access(&mut a, &mut b, archive, Role::Viewer, false) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let key = Ref {
        archive,
        item: Uuid::now_v7(),
    };
    assert!(edit(&mut b, key, None, "Not permitted").is_err());
    match access(&mut a, &mut b, archive, Role::Owner, true) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    assert!(a.change(archive, Policy::Rotate, Timestamp::now()).is_err());
    match access(&mut b, &mut a, archive, Role::Participant, false) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    assert!(edit(&mut a, key, None, "Not permitted").is_err());
    match edit(&mut b, key, None, "New owner") {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let archive = match a.add_archive("Current only", true) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match publish(&mut a, archive) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let scope = match invite(&mut a, &mut b, archive, History::Current, Kind::Shared) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    for account in [a.account(), b.account()] {
        assert!(
            a.change(
                archive,
                Policy::Access {
                    epoch: scope.epoch,
                    account,
                    role: Role::Owner,
                    transfer: true
                },
                Timestamp::now()
            )
            .is_err()
        );
    }
    Ok(())
}
