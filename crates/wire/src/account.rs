//! Opaque account and device handles exchanged after strong authentication.

use crate::device::Identity;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Registration associates a public device with an authenticated account.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Enrollment {
    pub device: Identity,
    pub invite: Option<String>,
}

/// Credentials have no Debug representation.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Session {
    pub account: Uuid,
    pub device: Uuid,
    pub access: String,
    pub expires: Timestamp,
    pub refresh: String,
}

impl Drop for Session {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.access.zeroize();
        self.refresh.zeroize();
    }
}

/// The same keyed database identity is checked when opening a service and when backing it up.
pub struct Lookup(zeroize::Zeroizing<[u8; 32]>);

impl Lookup {
    /// Derive the lookup key independently of the encrypted factor key.
    pub fn new(secret: &[u8; 32]) -> Self {
        Self(zeroize::Zeroizing::new(blake3::derive_key(
            "sillok accounts lookup v1",
            secret,
        )))
    }

    /// Bind both the identifier class and owner to avoid cross-purpose comparisons.
    pub fn digest(&self, domain: &'static str, owner: Uuid, data: &[u8]) -> [u8; 32] {
        let mut hash = blake3::Hasher::new_keyed(&self.0);
        hash.update(domain.as_bytes())
            .update(&[0])
            .update(owner.as_bytes())
            .update(data);
        *hash.finalize().as_bytes()
    }

    /// A copied deployment key from a different server cannot restore the registered account factors.
    pub fn binding(&self) -> [u8; 32] {
        self.digest("account key check", Uuid::nil(), b"sillok")
    }
}
