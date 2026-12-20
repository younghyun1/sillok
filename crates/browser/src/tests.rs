//! Verify multipart storage without a browser or a plaintext SQLite file.
use crate::{
    blocks::{Index, Reader, Root},
    error::{Error, Result},
};
use sillok_wire::local::Kit;

const PASSWORD: &str = "synthetic browser password";

#[test]
fn authenticate_each_block_and_commit_only_the_changed_one() -> Result<()> {
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut store = match Index::create(PASSWORD, &kit) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut data = vec![45; 40960];
    let result = match store.stage(&data) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Some(first) = result else {
        return Err(Error::Invalid);
    };
    let encoded = match serde_json::to_value(&first.root) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let root: Root = match serde_json::from_value(encoded) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let id = root.revision;
    assert_eq!(first.total, 3);
    let mut reader = match Reader::new(root, PASSWORD, None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(reader.append(0, &first.blocks[1].1).is_err());
    for (pos, packet) in first.blocks {
        match reader.append(pos, &packet) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    assert!(reader.complete());
    assert_eq!(reader.image.as_slice(), data);
    match store.published(id) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let same = match store.stage(&data) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(same.is_none());
    data[30000] = 3;
    let next = match store.stage(&data) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Some(delta) = next else {
        return Err(Error::Invalid);
    };
    assert_eq!(delta.base, Some(id));
    assert_eq!(delta.blocks.len(), 1);
    assert_eq!(delta.blocks.first().map(|v| v.0), Some(1));
    assert!(store.stage(&data).is_err());
    Ok(())
}
#[test]
fn recovery_reencrypts_all_blocks_and_replaces_the_kit() -> Result<()> {
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let new = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut index = match Index::create(PASSWORD, &kit) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let bytes = [2u8; 32768];
    let first = match index.stage(&bytes) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Some(first) = first else {
        return Err(Error::Invalid);
    };
    let encoded = match serde_json::to_vec(&first.root) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let root = match serde_json::from_slice(&encoded) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut reader = match Reader::new(
        root,
        "a new secure browser password",
        Some((&kit.reveal(), &new.reveal())),
    ) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    for (at, packet) in &first.blocks {
        match reader.append(*at, packet) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    assert!(reader.complete());
    let changed = match reader.index.stage(&reader.image) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Some(changed) = changed else {
        return Err(Error::Invalid);
    };
    assert_eq!(changed.blocks.len(), 2);
    assert_ne!(changed.blocks, first.blocks);
    assert!(changed.root.header.recover(&kit).is_err());
    assert!(changed.root.header.recover(&new).is_ok());
    let encoded = match serde_json::to_vec(&changed.root) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let root = match serde_json::from_slice(&encoded) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut reader = match Reader::new(root, "a new secure browser password", None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(reader.append(0, &first.blocks[0].1).is_err());
    for (at, packet) in &changed.blocks {
        match reader.append(*at, packet) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    assert!(reader.complete());
    assert_eq!(reader.image.as_slice(), bytes);
    Ok(())
}
