//! Short-lived browser unlock. Only a per-session wrapping key crosses the worker's WASM
//! boundary. The database key, password header and recovery credential stay independent.
use crate::{
    blocks::Index,
    error::{Error, Result},
    reader::Reader,
    snapshot::Root,
};
use sillok_wire::box_key::{Ciphertext, Key};
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

/// A first sign-in can bind an empty, previously local vault to a service account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Identity {
    pub account: Uuid,
    pub device: Uuid,
}

/// Erase the worker-provided buffer even when parsing fails.
pub(super) fn take(bytes: &mut [u8]) -> Result<Key> {
    let result = Key::read(bytes);
    bytes.zeroize();
    match result {
        Ok(value) => Ok(value),
        Err(_) => Err(Error::Invalid),
    }
}

/// Bind the wrapping operation to one local password profile, across ordinary revisions.
fn context(profile: Uuid) -> Result<Vec<u8>> {
    match serde_json::to_vec(&("sillok-browser-unlock-v1", profile)) {
        Ok(value) => Ok(value),
        Err(error) => Err(error.into()),
    }
}

/// Only encrypted key bytes are saved. This record is never included in exports.
pub(super) fn seal(index: &Index, wrapping: Key, identity: Identity) -> Result<String> {
    let aad = match context(index.profile()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut bytes = Zeroizing::new([0_u8; 64]);
    bytes[..32].copy_from_slice(index.key().expose());
    bytes[32..48].copy_from_slice(identity.account.as_bytes());
    bytes[48..].copy_from_slice(identity.device.as_bytes());
    let packet = match wrapping.seal(&aad, bytes.as_slice()) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match serde_json::to_string(&packet) {
        Ok(value) => Ok(value),
        Err(error) => Err(error.into()),
    }
}

/// Restore exactly one storage key. Neither a new password nor recovery is possible here.
pub(super) fn open(root: Root, wrapping: Key, packet: &str) -> Result<(Reader, Identity)> {
    if packet.len() > 256 {
        return Err(Error::Invalid);
    }
    if let Err(error) = Reader::validate(&root) {
        return Err(error);
    }
    let aad = match context(root.header.profile) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let packet: Ciphertext = match serde_json::from_str(packet) {
        Ok(value) => value,
        Err(_) => return Err(Error::Locked),
    };
    let raw = match wrapping.open(&aad, &packet) {
        Ok(value) => value,
        Err(_) => return Err(Error::Locked),
    };
    drop(wrapping);
    let Some((material, binding)) = raw.split_first_chunk::<32>() else {
        return Err(Error::Locked);
    };
    let ([account, device], []) = binding.as_chunks::<16>() else {
        return Err(Error::Locked);
    };
    let identity = Identity {
        account: Uuid::from_bytes(*account),
        device: Uuid::from_bytes(*device),
    };
    let key = match Key::read(material) {
        Ok(value) => value,
        Err(_) => return Err(Error::Locked),
    };
    drop(raw);
    match Reader::authenticate(root, key, None) {
        Ok(reader) => Ok((reader, identity)),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
#[path = "lease_tests.rs"]
mod tests;
