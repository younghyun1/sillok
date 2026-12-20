//! Independent ways to unwrap a local profile key. No login secret leaves the device.

use crate::{
    Error, Result, VERSION,
    box_key::{Ciphertext, Cost, Key},
};
use data_encoding::BASE32_NOPAD;
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroizing;

/// The key file can be included in an encrypted-profile backup. Neither path stores a plaintext key.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Header {
    pub version: u16,
    pub profile: Uuid,
    salt: [u8; 16],
    password: Ciphertext,
    recovery: Ciphertext,
    pub cost: Cost,
}

/// A kit belongs off-device. Never format it in logs, argv or a debug representation.
pub struct Kit(Key);

impl Kit {
    /// A high-entropy offline recovery key, independent of any recipient or password.
    pub fn generate() -> Result<Self> {
        let key = match Key::random() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self(key))
    }

    /// Explicit recovery-only presentation.
    pub fn reveal(&self) -> Zeroizing<String> {
        Zeroizing::new(BASE32_NOPAD.encode(self.0.expose()))
    }

    /// Accept only the canonical spelling of a 256-bit recovery key.
    pub fn parse(input: &str) -> Result<Self> {
        let text = input.trim();
        if text.len() != 52 {
            return Err(Error::Invalid);
        }
        let bytes = match BASE32_NOPAD.decode(text.as_bytes()) {
            Ok(value) => Zeroizing::new(value),
            Err(_) => return Err(Error::Authentication),
        };
        let key = match Key::read(&bytes) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self(key))
    }
}

impl Header {
    /// Bind the wrapped database key to the profile and the KDF policy.
    pub fn create(profile: Uuid, password: &str, kit: &Kit, key: &Key, cost: Cost) -> Result<Self> {
        let mut salt = [0; 16];
        match getrandom::fill(&mut salt) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let protected = match wrap(profile, password, &salt, key, cost) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let context = match serde_json::to_vec(&("sillok-recovery", VERSION, profile)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let recovery = match kit.0.seal(&context, key.expose()) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self {
            cost,
            version: VERSION,
            profile,
            salt,
            password: protected,
            recovery,
        })
    }

    /// Invalidate the previous password wrapper without rewriting the entire vault.
    pub fn replace_password(&mut self, password: &str, key: &Key) -> Result<()> {
        let mut salt = [0; 16];
        match getrandom::fill(&mut salt) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let protected = match wrap(self.profile, password, &salt, key, self.cost) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        self.password = protected;
        self.salt = salt;
        Ok(())
    }

    /// Derive only after bounded header parsing and a version check.
    pub fn unlock(&self, password: &str) -> Result<Key> {
        if self.version != VERSION {
            return Err(Error::Version);
        }
        let wrapper = match Key::derive(password.as_bytes(), &self.salt, self.cost) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let context = match serde_json::to_vec(&("sillok-v2-vault", self.profile, self.cost)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let data = match wrapper.open(&context, &self.password) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Key::read(&data)
    }

    /// The caller must also verify the database key and profile id against the encrypted database.
    pub fn recover(&self, kit: &Kit) -> Result<Key> {
        if self.version != VERSION {
            return Err(Error::Version);
        }
        let context = match serde_json::to_vec(&("sillok-recovery", VERSION, self.profile)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let data = match kit.0.open(&context, &self.recovery) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Key::read(&data)
    }
}

/// Argon2id runs on a dedicated worker. Memory and passes are bounded.
fn wrap(
    profile: Uuid,
    password: &str,
    salt: &[u8; 16],
    key: &Key,
    cost: Cost,
) -> Result<Ciphertext> {
    if password.trim().chars().count() < 15 || password.len() > 1024 || profile.is_nil() {
        return Err(Error::Credentials);
    }
    let wrapper = match Key::derive(password.as_bytes(), salt, cost) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let context = match serde_json::to_vec(&("sillok-v2-vault", profile, cost)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    wrapper.seal(&context, key.expose())
}

/// Only the high-entropy offline kit protects an exported, independently
/// keyed SQLCipher image. The entire encrypted file digest is authenticated.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Backup {
    version: u16,
    pub profile: Uuid,
    pub bytes: u64,
    pub digest: [u8; 32],
    wrapped: Ciphertext,
}

impl Backup {
    /// Bind the size and digest to the profile before copying the image.
    pub fn create(
        kit: &Kit,
        profile: Uuid,
        bytes: u64,
        digest: [u8; 32],
        key: &Key,
    ) -> Result<Self> {
        let context = match serde_json::to_vec(&(
            "sillok-sqlcipher-backup-v1",
            VERSION,
            profile,
            bytes,
            digest,
        )) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let wrapped = match kit.0.seal(&context, key.expose()) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self {
            version: VERSION,
            profile,
            bytes,
            digest,
            wrapped,
        })
    }

    /// Opening the wrapping key never implies that the image itself was verified.
    pub fn open(&self, kit: &Kit) -> Result<Key> {
        if self.version != VERSION
            || self.profile.is_nil()
            || self.bytes == 0
            || !self.bytes.is_multiple_of(4096)
        {
            return Err(Error::Version);
        }
        let context = match serde_json::to_vec(&(
            "sillok-sqlcipher-backup-v1",
            self.version,
            self.profile,
            self.bytes,
            self.digest,
        )) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let key = match kit.0.open(&context, &self.wrapped) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Key::read(&key)
    }
}
