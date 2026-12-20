//! Independent ways to unwrap a local profile key. No login secret leaves the device.

use crate::{
    Error, Result, VERSION,
    box_key::{Ciphertext, Key, bytes},
};
use age::{pq, secrecy::ExposeSecret};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroizing;

/// The key file can be included in an encrypted-profile backup. Neither path stores a plaintext key.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Header {
    pub version: u16,
    pub profile: Uuid,
    salt: [u8; 16],
    password: Ciphertext,
    #[serde(with = "bytes")]
    recovery: Vec<u8>,
}

/// A kit belongs off-device. Never format it in logs, argv or a debug representation.
pub struct Kit(pq::Identity);

impl Kit {
    /// Generate the kit before enrollment so the user can confirm possession.
    pub fn generate() -> Self {
        Self(pq::Identity::generate())
    }

    /// Explicit recovery-only presentation.
    pub fn reveal(&self) -> Zeroizing<String> {
        Zeroizing::new(self.0.to_string().expose_secret().to_owned())
    }

    /// A malformed or classical identity must not unlock this format.
    pub fn parse(input: &str) -> Result<Self> {
        if input.len() > 256 {
            return Err(Error::Invalid);
        }
        match input.trim().parse::<pq::Identity>() {
            Ok(value) => Ok(Self(value)),
            Err(_) => Err(Error::Authentication),
        }
    }
}

impl Header {
    /// Bind the wrapped database key to the profile and the KDF policy.
    pub fn create(profile: Uuid, password: &str, kit: &Kit, key: &Key) -> Result<Self> {
        let mut salt = [0; 16];
        match getrandom::fill(&mut salt) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let protected = match wrap(profile, password, &salt, key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut data = Zeroizing::new(Vec::with_capacity(48));
        data.extend_from_slice(profile.as_bytes());
        data.extend_from_slice(key.expose());
        let recovery = match age::encrypt(&kit.0.to_public(), &data) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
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
        let protected = match wrap(self.profile, password, &salt, key) {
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
        let wrapper = match Key::derive(password.as_bytes(), &self.salt) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let context = match serde_json::to_vec(&("sillok-v2-vault", self.profile)) {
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
        if self.version != VERSION || self.recovery.len() > 8192 {
            return Err(Error::Version);
        }
        let data = match age::decrypt(&kit.0, &self.recovery) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let data = Zeroizing::new(data);
        match data.strip_prefix(self.profile.as_bytes().as_slice()) {
            Some(key) => Key::read(key),
            None => Err(Error::Scope),
        }
    }
}

/// Argon2id runs on a dedicated worker. One profile derivation uses 64 MiB.
fn wrap(profile: Uuid, password: &str, salt: &[u8; 16], key: &Key) -> Result<Ciphertext> {
    if password.trim().chars().count() < 15 || password.len() > 1024 || profile.is_nil() {
        return Err(Error::Credentials);
    }
    let wrapper = match Key::derive(password.as_bytes(), salt) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let context = match serde_json::to_vec(&("sillok-v2-vault", profile)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    wrapper.seal(&context, key.expose())
}
