//! Temporary credentials authenticate the same current manifest as the durable password.
use super::*;
use sillok_wire::local::Kit;

/// Keep the synthetic storage boundary identical to an IDB root read.
fn root(raw: &str) -> Result<Root> {
    match serde_json::from_str(raw) {
        Ok(value) => Ok(value),
        Err(error) => Err(error.into()),
    }
}

#[test]
fn wrapping_input_is_consumed_even_on_invalid_length() {
    for len in [0, 1, 31, 32, 33] {
        let mut bytes = vec![31; len];
        assert_eq!(take(&mut bytes).is_ok(), len == 32);
        assert!(bytes.iter().all(|v| *v == 0));
    }
}

#[test]
fn temporary_unlock_is_profile_bound_and_still_authenticates_every_block() -> Result<()> {
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut index = match Index::create("test vault with temporary unlock", &kit) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let data = vec![27; 4096];
    let first = match index.stage(&data) {
        Ok(Some(value)) => value,
        Ok(None) => return Err(Error::Invalid),
        Err(error) => return Err(error),
    };
    let revision = first.root.revision;
    let raw = match serde_json::to_string(&first.root) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let encrypted = match index.packet(&data, 0) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if let Err(error) = index.published(revision) {
        return Err(error);
    }
    let key = || take(&mut [7; 32]);
    let identity = Identity {
        account: Uuid::now_v7(),
        device: Uuid::now_v7(),
    };
    let packet = match key().and_then(|k| seal(&index, k, identity)) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let resume = |root, key, value: &str| open(root, key, value);
    let fresh = || root(&raw);
    let grants = || fresh().and_then(|r| key().map(|k| (r, k)));
    let (mut wrong, material) = match grants() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    wrong.header.profile = Uuid::now_v7();
    assert!(resume(wrong, material, &packet).is_err());
    let (mut changed, material) = match grants() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    changed.revision = Uuid::now_v7();
    assert!(resume(changed, material, &packet).is_err());
    let (original, wrong) = match fresh().and_then(|r| take(&mut [8; 32]).map(|k| (r, k))) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(resume(original, wrong, &packet).is_err());
    let (mut reader, restored) = match grants().and_then(|(root, k)| open(root, k, &packet)) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(restored, identity);
    assert!(!reader.complete());
    if let Err(error) = reader.append(0, &encrypted) {
        return Err(error);
    }
    assert!(reader.complete());
    assert_eq!(reader.image.as_slice(), data);
    Ok(())
}
