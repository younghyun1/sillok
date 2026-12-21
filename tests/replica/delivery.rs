//! Simulated durable relay. Exercise serialized pages, receipt loss and replay without mock cryptography.

use super::archive::{Result, pin};
use jiff::Timestamp;
use sillok::vault::{profile::Vault, replica::outbox::Route};
use sillok_core::{
    client::{Mutation, Ref},
    task::{Change, Item},
};
use sillok_wire::{
    download::Download,
    protocol::Receipt,
    transfer::{Accepted, Delivered, Delivery, Range},
};
use uuid::Uuid;

/// Keep the old version in an event, never in the replacement's title.
pub fn edit(v: &mut Vault, key: Ref, base: Option<Uuid>, name: &str) -> Result<Uuid> {
    let id = Uuid::now_v7();
    let item = Box::new(Item {
        id: key.item,
        title: name.into(),
        ..Default::default()
    });
    match v.commit(
        key.archive,
        vec![Mutation {
            id,
            change: Change::Save { base, item },
        }],
        Timestamp::now(),
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(id)
}

/// Freeze the outgoing object, re-stage after a lost reply, and commit through an authenticated echo.
pub fn upload(v: &mut Vault, id: Uuid) -> Result<Vec<u8>> {
    let prior = match pin(v, id) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let signer = match v.worker_device() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let work = match v.outgoing(id, Route::Service) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Some(work) = work else {
        return Err("missing pending edits".into());
    };
    let request = match work.seal(&signer) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (first, _) = match v.stage(request, Route::Service) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let work = match v.outgoing(id, Route::Service) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Some(work) = work else {
        return Err("pending edits lost before receipt".into());
    };
    let request = match work.seal(&signer) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (second, sent) = match v.stage(request, Route::Service) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let first = match serde_json::to_vec(&first.batch) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let retried = match serde_json::to_vec(&second.batch) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(first, retried);
    match second.verify(
        &signer.identity(),
        prior.scope,
        prior.role,
        retried.len(),
        false,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let mut cursor = prior.cursor;
    let mut receipts = Vec::new();
    let mut entries = Vec::new();
    for object in second.batch.changes {
        cursor.position += 1;
        receipts.push(Receipt {
            operation: object.header.operation,
            position: cursor.position,
        });
        entries.push(Delivered {
            position: cursor.position,
            object,
            proof: 0,
        });
    }
    let page = Delivery {
        after: prior.cursor,
        head: cursor.position,
        entries,
        proofs: vec![second.checkpoint],
    };
    let bytes = match serde_json::to_vec(&page) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match v.accepted(
        sent,
        Accepted { cursor, receipts },
        Timestamp::now().as_millisecond(),
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let remaining = match v.outgoing(id, Route::Service) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(remaining.is_none());
    match apply(v, id, &bytes) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(bytes)
}

/// A failed page cannot move the cursor. An identical page delivered twice has no effect.
pub fn apply(v: &mut Vault, id: Uuid, bytes: &[u8]) -> Result<()> {
    let prior = match pin(v, id) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut corrupt: Delivery = match serde_json::from_slice(bytes) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let head = corrupt.head;
    let Some(first) = corrupt.entries.first_mut() else {
        return Err("empty page".into());
    };
    first.object.signature.clear();
    if let Ok(work) = v.incoming(prior, corrupt) {
        assert!(work.verify().is_err());
    }
    let check = match pin(v, id) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(check, prior);
    let range = Range {
        generation: prior.cursor.generation,
        after: prior.cursor.position,
        through: None,
    };
    let page = match Download::decode(bytes, range) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let work = match v.incoming_page(prior, page) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let checked = match work.verify() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let updated = match v.receive(checked, Timestamp::now()) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(updated.cursor.position, head);
    let duplicate = match serde_json::from_slice(bytes) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(v.incoming(prior, duplicate).is_err());
    Ok(())
}

/// Multiple checkpoints can share one credential lookup. Each signature must
/// still authenticate its own digest list before the cursor can advance.
#[test]
fn repeated_signer_requires_independent_checkpoint_signatures() -> Result<()> {
    use super::archive::{profile, publish};
    use sillok_wire::checkpoint::Checkpoint;

    let dir = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut vault = match profile(&dir.path().join("batches"), None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let archive = vault.personal();
    let prior = match publish(&mut vault, archive) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    for label in ["First", "Second"] {
        let key = Ref {
            archive,
            item: Uuid::now_v7(),
        };
        match edit(&mut vault, key, None, label) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let device = match vault.worker_device() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let work = match vault.outgoing(archive, Route::Service) {
        Ok(Some(value)) => value,
        Ok(None) => return Err("missing edits".into()),
        Err(error) => return Err(error.into()),
    };
    let upload = match work.seal(&device) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut page = Delivery {
        after: prior.cursor,
        head: 2,
        entries: Vec::new(),
        proofs: Vec::new(),
    };
    for (index, object) in upload.batch.changes.into_iter().enumerate() {
        let proof = match Checkpoint::create(&device, prior.scope, std::slice::from_ref(&object)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        page.proofs.push(proof);
        page.entries.push(Delivered {
            position: index as i64 + 1,
            proof: index as u16,
            object,
        });
    }
    drop(device);
    let valid = match serde_json::to_vec(&page) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let [_, second] = page.proofs.as_mut_slice() else {
        return Err("expected two proofs".into());
    };
    // This is a real signature from the same identity over the combined batch.
    second.proof = upload.checkpoint.proof;
    let incoming = match vault.incoming(prior, page) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(incoming.verify().is_err());
    match pin(&vault, archive) {
        Ok(current) => assert_eq!(current, prior),
        Err(error) => return Err(error),
    }
    apply(&mut vault, archive, &valid)
}
