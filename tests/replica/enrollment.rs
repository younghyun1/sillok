//! Keep enrollment independent of upload replay.

use super::archive::{Result, pin};
use jiff::Timestamp;
use sillok::{
    local::network::Kind,
    vault::{
        profile::Vault,
        replica::{accept::Enrollment, advance::NextEpoch, sharing::Policy},
    },
};
use sillok_core::policy::{History, Role, Scope};
use sillok_wire::{
    admission::Introduction,
    directory::{Admission, Contact, Head},
    membership::Rotation,
    protocol::Cursor,
};
use uuid::Uuid;
/// Two clients receive the same signed membership but only their own grants.
pub(super) fn parcel(doc: &[u8], v: &Vault, issuer: &Vault) -> Result<Admission> {
    let signer = match issuer.worker_device() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let rotation: Rotation = match serde_json::from_slice(doc) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let grant = rotation
        .grants
        .into_iter()
        .find(|g| g.invitation.device == v.device());
    Ok(Admission {
        membership: rotation.membership,
        issuer: Contact {
            account: issuer.account(),
            identity: signer.identity(),
        },
        grant,
        snapshot: rotation.snapshot,
    })
}

/// Simulate a recipient comparing independently supplied issuer and grant codes.
pub fn invite(
    owner: &mut Vault,
    guest: &mut Vault,
    id: Uuid,
    history: History,
    kind: Kind,
) -> Result<Scope> {
    let prior = match pin(owner, id) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let sender = match owner.worker_device() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let receiver = match guest.worker_device() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let contact = Contact {
        account: guest.account(),
        identity: receiver.identity(),
    };
    let fingerprint = match guest.fingerprint() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let role = if kind == Kind::Shared {
        Role::Editor
    } else {
        Role::Owner
    };
    let now = Timestamp::now();
    let change = match owner.change(
        id,
        Policy::Invite {
            contact,
            fingerprint,
            role,
            history,
        },
        now,
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let prepared = match change.sign(&sender) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let rotation = match owner.stage_change(prepared) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let bytes = match serde_json::to_vec(&rotation) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let digest = match rotation.membership.pin() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let scope = rotation.membership.roster.scope;
    let peer = match rotation
        .membership
        .roster
        .member(guest.account(), guest.device())
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let cursor = if history == History::New {
        Cursor {
            generation: Uuid::now_v7(),
            position: 0,
        }
    } else {
        prior.cursor
    };
    let head = Head {
        scope,
        cursor,
        pin: digest,
        role,
        after: peer.after,
        since: peer.since,
        joined: scope.epoch,
        accepted: false,
        blocked: false,
        acknowledged: peer.after,
    };
    let data = match parcel(&bytes, guest, owner) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let intro = match Introduction::inspect(head, data, guest.account(), &receiver.identity(), now)
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match guest.offer(&intro) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let c = match guest.connections() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(c.invitations.len(), 1);
    let issuer = match owner.fingerprint() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let verified = intro.pin.clone();
    let mut past = Vec::new();
    if history == History::Full {
        for epoch in 1..scope.epoch {
            let item = match owner.roster(Scope { epoch, ..scope }) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            past.push(item);
        }
    }
    let granted = match intro.open(&receiver, &issuer, &verified, past, now) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(granted.history, history);
    let enrollment = Enrollment {
        kind,
        name: "Studio".into(),
        granted,
    };
    match guest.join(enrollment, now) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    if history == History::New {
        let created = match owner.cohort(
            Head {
                accepted: true,
                role: Role::Owner,
                ..head
            },
            &rotation.membership,
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        assert!(created);
    } else {
        let previous = match owner.roster(prior.scope) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let data = match parcel(&bytes, owner, owner) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let next = match NextEpoch::verify(prior, &previous, data, owner.account(), &sender) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match owner.advance(next, now) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    let a = match pin(owner, scope.archive) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let b = match pin(guest, scope.archive) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(a.pin, b.pin);
    Ok(scope)
}
