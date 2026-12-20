//! A server-only account key. It is independent from the end-to-end archive keys.

use crate::error::{Error, Result};
use data_encoding::BASE64URL_NOPAD;
use nutype::nutype;
use sillok_wire::box_key::{Ciphertext, Key};
use uuid::Uuid;
use zeroize::Zeroizing;

#[nutype(sanitize(trim,lowercase),validate(predicate=valid_name),derive(AsRef,TryFrom,PartialEq,Eq))]
pub struct Name(String);

/// Restrict identifiers to an unambiguous alphabet. Display names and vault data are unrestricted.
fn valid_name(name: &str) -> bool {
    (3..=48).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.')
        })
}

/// Separate keys for keyed lookups and authenticated credential storage.
pub struct Keys {
    index: Zeroizing<[u8; 32]>,
    credentials: Key,
}

impl Keys {
    /// Read a canonical base64url-encoded 256-bit key from a restricted deployment file.
    pub fn load(text: &str) -> Result<Self> {
        if text.len() != 43 {
            return Err(Error::Config);
        }
        let mut key = Zeroizing::new([0u8; 32]);
        if BASE64URL_NOPAD
            .decode_mut(text.as_bytes(), key.as_mut())
            .is_err()
        {
            return Err(Error::Config);
        }
        let index = Zeroizing::new(blake3::derive_key(
            "sillok accounts lookup v1",
            key.as_ref(),
        ));
        let seal = Zeroizing::new(blake3::derive_key(
            "sillok accounts encrypted factors v1",
            key.as_ref(),
        ));
        let credentials = match Key::read(seal.as_ref()) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(Self { index, credentials })
    }

    /// Distinct domains bind identifier types and the owning authenticator.
    pub fn digest(&self, domain: &'static str, owner: Uuid, data: &[u8]) -> [u8; 32] {
        let mut hash = blake3::Hasher::new_keyed(&self.index);
        hash.update(domain.as_bytes())
            .update(&[0])
            .update(owner.as_bytes())
            .update(data);
        *hash.finalize().as_bytes()
    }

    /// Bound invitations use the same case folding as account enrollment.
    pub fn subject(&self, name: &Name) -> [u8; 32] {
        self.digest("username", Uuid::nil(), name.as_ref().as_bytes())
    }

    /// Database access alone should not disclose OTP seeds, password verifiers or credential material.
    pub fn wrap(&self, owner: Uuid, field: &'static str, bytes: &[u8]) -> Result<Vec<u8>> {
        let aad = self.digest("factor", owner, field.as_bytes());
        let value = match self.credentials.seal(&aad, bytes) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let stored = match serde_json::to_vec(&value) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(stored)
    }

    /// Treat tampering and use with a different account as a failed authentication.
    pub fn open(
        &self,
        owner: Uuid,
        field: &'static str,
        stored: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>> {
        let sealed: Ciphertext = match serde_json::from_slice(stored) {
            Ok(value) => value,
            Err(_) => return Err(Error::Unauthorized),
        };
        let aad = self.digest("factor", owner, field.as_bytes());
        match self.credentials.open(&aad, &sealed) {
            Ok(bytes) => Ok(bytes),
            Err(_) => Err(Error::Unauthorized),
        }
    }
}
