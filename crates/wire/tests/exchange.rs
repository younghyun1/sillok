//! Only synthetic identities and content. The relay has public keys and encrypted objects.

use jiff::Timestamp;
use sillok_core::{
    policy::{History, Role, Scope},
    task::{Change, Event, Item},
};
use sillok_wire::{
    Result,
    box_key::Key,
    device::Device,
    envelope::Envelope,
    grant::{Grant, Invitation},
    local::{Header, Kit},
};
use uuid::Uuid;

#[test]
fn header_substitution_and_credential_rotation_fail_closed() -> Result<()> {
    let secret = match Key::random() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let password = "sample credentials for an isolated profile";
    let mut header = match Header::create(
        Uuid::from_u128(1),
        password,
        &kit,
        &secret,
        sillok_wire::box_key::Cost::PORTABLE,
    ) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(header.unlock("incorrect").is_err());
    let original = match header.unlock(password) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(secret.expose(), original.expose());
    let restored = match header.recover(&kit) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(secret.expose(), restored.expose());
    let wrong = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(header.recover(&wrong).is_err());
    match header.replace_password("a different synthetic password", &secret) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    assert!(header.unlock(password).is_err());
    header.profile = Uuid::from_u128(2);
    assert!(header.recover(&kit).is_err());
    assert!(header.unlock("a different synthetic password").is_err());
    Ok(())
}

#[test]
fn object_is_bound_to_scope_signer_and_class() -> Result<()> {
    let id = Uuid::from_u128;
    let scope = Scope {
        archive: id(1),
        stream: id(2),
        epoch: 1,
    };
    let signer = match Device::generate(id(3)) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let key = match Key::random() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let actor = id(4);
    let event = Event {
        id: id(5),
        archive: scope.archive,
        author: actor,
        work: None,
        recorded: Timestamp::UNIX_EPOCH,
        change: Change::Save {
            base: None,
            item: Box::new(Item {
                id: id(6),
                title: "PRIVATE_CANARY".into(),
                ..Item::default()
            }),
        },
    };
    let mut sealed = match Envelope::seal(&event, &signer, &key, scope) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let identity = signer.identity();
    let bytes = match serde_json::to_string(&sealed) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(!bytes.contains("PRIVATE_CANARY"));
    let actual = match sealed.open(&identity, actor, scope, Role::Editor, &key) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(event, actual);
    assert!(sealed.verify(&identity, scope, Role::Participant).is_err());
    assert!(
        sealed
            .verify(&identity, Scope { epoch: 2, ..scope }, Role::Owner)
            .is_err()
    );
    assert!(
        sealed
            .open(&identity, id(8), scope, Role::Owner, &key)
            .is_err()
    );
    sealed.sealed.data[0] ^= 1;
    assert!(sealed.verify(&identity, scope, Role::Owner).is_err());
    Ok(())
}

#[test]
fn invitation_requires_pinned_owner_and_named_recipient() -> Result<()> {
    let id = Uuid::from_u128;
    let owner = match Device::generate(id(1)) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let guest = match Device::generate(id(2)) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let stranger = match Device::generate(id(3)) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let current = match Key::random() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let previous = Scope {
        archive: id(4),
        stream: id(5),
        epoch: 1,
    };
    let account = id(6);
    let recipient = guest.identity();
    let fingerprint = match recipient.fingerprint() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let inv = Invitation {
        id: id(7),
        account,
        device: guest.id,
        owner: owner.id,
        fingerprint,
        previous,
        next: Scope {
            epoch: 2,
            ..previous
        },
        role: Role::Participant,
        history: History::Current,
        previous_head: [42; 32],
        expires: Timestamp::MAX,
    };
    let mut grant = match Grant::create(inv, &owner, &recipient, &current, &[]) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let now = Timestamp::UNIX_EPOCH;
    let trusted = owner.identity();
    let keys = match grant.open(&trusted, account, &guest, &[42; 32], now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(keys.current.expose(), current.expose());
    assert!(keys.previous.is_empty());
    assert!(
        grant
            .open(&trusted, account, &stranger, &[42; 32], now)
            .is_err()
    );
    assert!(
        grant
            .open(&trusted, account, &guest, &[41; 32], now)
            .is_err()
    );
    grant.invitation.role = Role::Owner;
    assert!(
        grant
            .open(&trusted, account, &guest, &[42; 32], now)
            .is_err()
    );
    Ok(())
}
