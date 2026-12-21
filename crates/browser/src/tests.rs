//! Verify multipart storage without a browser or a plaintext SQLite file.
use crate::{
    blocks::Index,
    error::{Error, Result},
    reader::Reader,
    snapshot::Root,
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
    assert_eq!(first.blocks, [0, 1, 2]);
    assert!(store.published(id).is_err());
    assert!(store.packet(&data, 1).is_err());
    for pos in 0..3 {
        let packet = match store.packet(&data, pos) {
            Ok(packet) => packet,
            Err(error) => return Err(error),
        };
        assert!(reader.append(pos + 1, &packet).is_err());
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
    assert_eq!(delta.blocks, [1]);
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
    let mut original = Vec::new();
    for at in 0..2 {
        let packet = match index.packet(&bytes, at) {
            Ok(packet) => packet,
            Err(error) => return Err(error),
        };
        match reader.append(at, &packet) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        original.push(packet);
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
    let mut recovered = match Reader::new(root, "a new secure browser password", None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    for (at, old) in original.iter().enumerate() {
        assert!(recovered.append(at, old).is_err());
        let packet = match reader.index.packet(&reader.image, at) {
            Ok(packet) => packet,
            Err(error) => return Err(error),
        };
        assert_ne!(old, &packet);
        match recovered.append(at, &packet) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    assert!(recovered.complete());
    assert_eq!(recovered.image.as_slice(), bytes);
    recovered.index.imported();
    let full = match recovered.index.stage(&recovered.image) {
        Ok(Some(data)) => data,
        Ok(None) => return Err(Error::Invalid),
        Err(error) => return Err(error),
    };
    assert!(full.base.is_none());
    assert_eq!(full.blocks, [0, 1]);
    Ok(())
}

#[test]
fn packed_manifest_preserves_the_full_image_and_rejects_invalid_lengths() -> Result<()> {
    use crate::snapshot::{Manifest, ORIGINAL_MAX, PACKED, PACKED_LIMIT, ROOT_LIMIT, VERSION};
    use sillok::vault::browser_limits::{BLOCK_BYTES, MAX_IMAGE, PAGE_BYTES};
    for len in [ORIGINAL_MAX, ORIGINAL_MAX + PAGE_BYTES, MAX_IMAGE] {
        let digest = [255; 32];
        let source = Manifest {
            len,
            hashes: vec![digest; len.div_ceil(BLOCK_BYTES)],
        };
        let (version, mut bytes) = match source.encode() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(version, if len == ORIGINAL_MAX { VERSION } else { PACKED });
        assert!(bytes.len() <= PACKED_LIMIT);
        assert!((bytes.len() + 16).div_ceil(3) * 4 + 4096 < ROOT_LIMIT);
        let restored = match Manifest::decode(version, &bytes) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(restored.len, len);
        assert_eq!(restored.hashes, source.hashes);
        assert!(Manifest::decode(0, &bytes).is_err());
        bytes.pop();
        assert!(Manifest::decode(version, &bytes).is_err());
    }
    let mut bytes = (MAX_IMAGE as u32 + PAGE_BYTES as u32)
        .to_le_bytes()
        .to_vec();
    bytes.resize(PACKED_LIMIT + 32, 1);
    assert!(Manifest::decode(PACKED, &bytes).is_err());
    Ok(())
}
