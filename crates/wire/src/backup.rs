//! Dedicated relay backup signatures. The signer has no device, release or decryption privileges.
use crate::{
    Error, Result,
    box_key::{Key, bytes},
    device::Proof,
    durable,
};
use ed25519_dalek::SigningKey;
use serde::{Deserialize, Serialize};

const DOMAIN: &str = "sillok-relay-backup-v1";

/// Reject malformed or non-canonical recipients before generating a publisher identity.
/// Only the reference age tool performs backup encryption and decryption.
pub fn valid_recipient(value: &str) -> bool {
    value.len() <= 4096
        && value.starts_with("age1pq1")
        && matches!(value.parse::<age::pq::Recipient>(), Ok(recipient) if recipient.to_string() == value)
}

/// Keep this pin with the offline recovery kit, independent of the Git server.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Verifier {
    ed: [u8; 32],
    #[serde(with = "bytes")]
    pq: Vec<u8>,
}

/// Independent, randomly provisioned seeds. Neither is a relay account secret.
pub struct Signer {
    ed: SigningKey,
    pq: Key,
}

impl Signer {
    /// Only accept the fixed-size material produced during backup provisioning.
    pub fn read(bytes: &[u8]) -> Result<Self> {
        let Some((classical, rest)) = bytes.split_first_chunk::<32>() else {
            return Err(Error::Invalid);
        };
        let pq = match Key::read(rest) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self {
            ed: SigningKey::from_bytes(classical),
            pq,
        })
    }

    /// Export only the two verifying keys.
    pub fn verifier(&self) -> Result<Verifier> {
        let pq = match durable::public(&self.pq) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Verifier {
            ed: self.ed.verifying_key().to_bytes(),
            pq,
        })
    }

    /// Sign a complete ordered inventory, including its predecessor.
    pub fn sign(&self, inventory: &impl Serialize) -> Result<Proof> {
        Proof::issue(&self.ed, &self.pq, DOMAIN, inventory)
    }
}

impl Verifier {
    /// The public recipient alone must never be sufficient to forge a valid snapshot.
    pub fn check(&self, inventory: &impl Serialize, proof: &Proof) -> Result<()> {
        proof.verify(&self.ed, &self.pq, DOMAIN, inventory)
    }
}
