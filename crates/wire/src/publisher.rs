//! Offline publisher keys have no login, account, recipient or archive privileges.
use crate::{
    Error, Result, VERSION,
    box_key::{Ciphertext, Cost, Key, bytes},
    device::Proof,
    durable,
    update::Release,
};
use ed25519_dalek::{SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// The signed release domain is independent of account enrollment.
const DOMAIN: &str = "software-update";

/// Only independently trusted public keys belong in the installation.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Publisher {
    verify: [u8; 32],
    #[serde(with = "bytes")]
    durable: Vec<u8>,
}

/// An offline, passphrase-wrapped signing pair. No recovery secret exists in the artifact.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyFile {
    version: u16,
    salt: [u8; 16],
    cost: Cost,
    encrypted: Ciphertext,
}

pub struct Signer {
    classical: SigningKey,
    pq: Key,
}

/// Updates require two separately provisioned signing pairs.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trust {
    pub publisher: Publisher,
    pub reviewer: Publisher,
}

impl Publisher {
    /// Verify key shape before provisioning a device.
    fn validate(&self) -> Result<()> {
        match VerifyingKey::from_bytes(&self.verify) {
            Ok(key) if !key.is_weak() && self.durable.len() == 2592 => Ok(()),
            _ => Err(Error::Invalid),
        }
    }

    /// Require both signatures over every field.
    pub(crate) fn check(&self, release: &Release, proof: &Proof) -> Result<()> {
        proof.verify(&self.verify, &self.durable, DOMAIN, release)
    }
}

impl Trust {
    /// Never count the same public key twice. Compare the resulting pin out of band.
    pub fn pin(&self) -> Result<String> {
        match self.publisher.validate() {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match self.reviewer.validate() {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if self.publisher.verify == self.reviewer.verify
            || self.publisher.durable == self.reviewer.durable
        {
            return Err(Error::Invalid);
        }
        let transcript = match serde_json::to_vec(&("sillok-update-keys", VERSION, self)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(blake3::hash(&transcript).to_hex().to_string())
    }
}

impl Signer {
    /// Generate independent random seeds on an offline host.
    pub fn generate() -> Result<Self> {
        let ed = match Key::random() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let pq = match Key::random() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self {
            classical: SigningKey::from_bytes(ed.expose()),
            pq,
        })
    }

    /// Only this public representation may be distributed to installers.
    pub fn public(&self) -> Result<Publisher> {
        let durable = match durable::public(&self.pq) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Publisher {
            verify: self.classical.verifying_key().to_bytes(),
            durable,
        })
    }

    /// The metadata is authenticated along with two fixed-width seeds.
    pub fn protect(&self, password: &str, cost: Cost) -> Result<KeyFile> {
        if password.trim().chars().count() < 15 || cost.kib < Cost::DESKTOP.kib {
            return Err(Error::Credentials);
        }
        let mut salt = [0; 16];
        match getrandom::fill(&mut salt) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let key = match Key::derive(password.as_bytes(), &salt, cost) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let aad = match serde_json::to_vec(&("sillok-offline-publisher", VERSION, salt, cost)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut seeds = Zeroizing::new([0; 64]);
        seeds[..32].copy_from_slice(self.classical.as_bytes());
        seeds[32..].copy_from_slice(self.pq.expose());
        let encrypted = match key.seal(&aad, &*seeds) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(KeyFile {
            version: VERSION,
            salt,
            cost,
            encrypted,
        })
    }

    /// Only the release signature operation is exposed to the publishing tool.
    pub(crate) fn approve(&self, release: &Release) -> Result<Proof> {
        Proof::issue(&self.classical, &self.pq, DOMAIN, release)
    }
}

impl KeyFile {
    /// Never downgrade the derivation settings on an imported signing file.
    pub fn unlock(&self, password: &str) -> Result<Signer> {
        if self.version != VERSION
            || self.cost.kib < Cost::DESKTOP.kib
            || self.encrypted.data.len() != 80
        {
            return Err(Error::Invalid);
        }
        let key = match Key::derive(password.as_bytes(), &self.salt, self.cost) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let aad = match serde_json::to_vec(&(
            "sillok-offline-publisher",
            VERSION,
            self.salt,
            self.cost,
        )) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let seeds = match key.open(&aad, &self.encrypted) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let ed = match <&[u8; 32]>::try_from(&seeds[..32]) {
            Ok(value) => value,
            Err(_) => return Err(Error::Invalid),
        };
        let pq = match Key::read(&seeds[32..]) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Signer {
            classical: SigningKey::from_bytes(ed),
            pq,
        })
    }
}
