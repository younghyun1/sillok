//! Only sealed factors and keyed digests cross into the persistence layer.

use jiff::Timestamp;
use uuid::Uuid;
use zeroize::Zeroizing;

/// A version increment invalidates every outstanding login or settings ceremony.
#[derive(Clone, Copy)]
pub struct Identity {
    pub handle: Uuid,
    pub subject: [u8; 32],
    pub version: i64,
}

/// A password is never a complete login method without its second factor.
pub struct Password {
    pub verifier: Vec<u8>,
    pub seed: Vec<u8>,
    pub step: i64,
}

/// Store each registered credential separately. The public key record is sealed at rest.
pub struct KeyRecord {
    pub digest: [u8; 32],
    pub sealed: Vec<u8>,
}

pub enum Factor {
    Password(Password),
    Passkey(KeyRecord),
}

pub type CodeSet = Vec<[u8; 32]>;

/// Publish all mandatory factors together, including the recovery code hashes.
pub struct Bundle {
    pub factor: Factor,
    pub codes: CodeSet,
}

/// The one-use result of a completed sign-in. First enrollment is deferred until PKCE redemption.
pub struct Grant {
    pub user: Identity,
    pub strong: Timestamp,
    pub initial: Option<Bundle>,
}

/// All changes require a preceding fresh authentication and invalidate other sessions.
pub enum Change {
    Add(Factor),
    Remove(Uuid),
    DisablePassword,
    Rotate(CodeSet),
    Reset(Bundle),
    EndSessions,
}

/// Opaque identifiers and dates allow the owner to remove one lost authenticator.
#[derive(serde::Serialize)]
pub struct Methods {
    pub password: bool,
    pub keys: Vec<(Uuid, Timestamp)>,
}

/// No plaintext password or OTP lives in the pending registration cache.
pub struct Pairing {
    pub verifier: Vec<u8>,
    pub seed: Vec<u8>,
}

/// Explicitly erase authentication input when a handler or worker finishes.
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(transparent)]
pub struct Secret(pub String);

impl Secret {
    /// Transfer ownership without another password allocation.
    pub fn take(mut self) -> Zeroizing<String> {
        Zeroizing::new(std::mem::take(&mut self.0))
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.0);
    }
}
