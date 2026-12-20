//! Device authorship and hybrid age recipient keys. Only public material crosses enrollment.

use crate::{
    Error, Result,
    box_key::{Key, bytes},
};
use age::{pq, secrecy::ExposeSecret};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use ml_dsa::{KeyInit, Keypair, MlDsa65, Verifier};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroizing;

/// Long-lived proofs require both signatures. Per-event receipts use Ed25519.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Proof {
    #[serde(with = "bytes")]
    ed: Vec<u8>,
    #[serde(with = "bytes")]
    pq: Vec<u8>,
}

/// A trusted device identity must be pinned independently of the relay.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    pub device: Uuid,
    pub verify: [u8; 32],
    #[serde(with = "bytes")]
    pub durable: Vec<u8>,
    pub recipient: String,
}

/// Created once per installation and saved inside the encrypted local profile.
pub struct Device {
    pub id: Uuid,
    signing: SigningKey,
    long_term: ml_dsa::SigningKey<MlDsa65>,
    pub(crate) receiver: pq::Identity,
}

impl Device {
    /// Independent seeds for the two signing schemes and the age recipient.
    pub fn generate(id: Uuid) -> Result<Self> {
        let ed = match Key::random() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let pq = match Key::random() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Self::restore(id, ed.expose(), pq.expose(), pq::Identity::generate())
    }

    /// Load keys from the encrypted device record.
    pub fn restore(id: Uuid, ed: &[u8], pq: &[u8], receiver: pq::Identity) -> Result<Self> {
        if id.is_nil() {
            return Err(Error::Invalid);
        }
        let ed = match <&[u8; 32]>::try_from(ed) {
            Ok(value) => value,
            Err(_) => return Err(Error::Invalid),
        };
        let seed = match <&ml_dsa::Seed>::try_from(pq) {
            Ok(value) => value,
            Err(_) => return Err(Error::Invalid),
        };
        Ok(Self {
            id,
            signing: SigningKey::from_bytes(ed),
            long_term: ml_dsa::SigningKey::from_seed(seed),
            receiver,
        })
    }

    /// Pass secret borrows directly to a persistence transaction.
    pub fn persist<T>(&self, save: impl FnOnce(&[u8], &[u8], &str) -> T) -> T {
        let secret = self.receiver.to_string();
        save(
            self.signing.as_bytes(),
            self.long_term.as_seed().as_slice(),
            secret.expose_secret(),
        )
    }

    /// Encode the public identity for an invitation or QR comparison.
    pub fn identity(&self) -> Identity {
        Identity {
            device: self.id,
            verify: self.signing.verifying_key().to_bytes(),
            durable: self.long_term.verifying_key().encode().to_vec(),
            recipient: self.receiver.to_public().to_string(),
        }
    }

    /// Sign only domain-prefixed canonical transcripts.
    pub(crate) fn sign(&self, data: &[u8]) -> Result<Vec<u8>> {
        let result: std::result::Result<Signature, _> = self.signing.try_sign(data);
        match result {
            Ok(value) => Ok(value.to_bytes().to_vec()),
            Err(_) => Err(Error::Authentication),
        }
    }

    /// Sign a checkpoint or manifest. Requiring both proofs prevents stripping either.
    pub fn attest(&self, domain: &str, body: &impl Serialize) -> Result<Proof> {
        let message = match serde_json::to_vec(&("sillok-v2-proof", domain, body)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let ed = match self.sign(&message) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let result: std::result::Result<ml_dsa::Signature<MlDsa65>, _> =
            self.long_term.try_sign(&message);
        match result {
            Ok(value) => Ok(Proof {
                ed,
                pq: value.encode().to_vec(),
            }),
            Err(_) => Err(Error::Authentication),
        }
    }

    /// Open an age hybrid object only after checking the sender's proof.
    pub(crate) fn receive(&self, packet: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        if packet.len() > crate::OBJECT_LIMIT {
            return Err(Error::Limit);
        }
        let plaintext = match age::decrypt(&self.receiver, packet) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(Zeroizing::new(plaintext))
    }
}

impl Identity {
    /// Display fingerprint for independent device approval.
    pub fn fingerprint(&self) -> Result<String> {
        let data = match serde_json::to_vec(&("sillok-v2-device", self)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(blake3::hash(&data).to_hex().to_string())
    }

    /// Hybrid recipients only. A classical age key cannot parse here.
    pub fn recipient(&self) -> Result<pq::Recipient> {
        if self.recipient.len() > 4096 {
            return Err(Error::Limit);
        }
        match self.recipient.parse::<pq::Recipient>() {
            Ok(key) => Ok(key),
            Err(_) => Err(Error::Invalid),
        }
    }

    /// Verify a signature with strict point and scalar validation.
    pub(crate) fn check(&self, data: &[u8], sig: &[u8]) -> Result<()> {
        let key = match VerifyingKey::from_bytes(&self.verify) {
            Ok(value) => value,
            Err(_) => return Err(Error::Invalid),
        };
        let sig = match Signature::from_slice(sig) {
            Ok(value) => value,
            Err(_) => return Err(Error::Invalid),
        };
        match key.verify_strict(data, &sig) {
            Ok(()) => Ok(()),
            Err(_) => Err(Error::Authentication),
        }
    }

    /// Verify both signatures using this independently trusted identity.
    pub fn verify_proof(&self, domain: &str, body: &impl Serialize, proof: &Proof) -> Result<()> {
        let message = match serde_json::to_vec(&("sillok-v2-proof", domain, body)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match self.check(&message, &proof.ed) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let key = match ml_dsa::VerifyingKey::<MlDsa65>::new_from_slice(&self.durable) {
            Ok(value) => value,
            Err(_) => return Err(Error::Invalid),
        };
        let sig = match ml_dsa::Signature::<MlDsa65>::try_from(proof.pq.as_slice()) {
            Ok(value) => value,
            Err(_) => return Err(Error::Invalid),
        };
        match key.verify(&message, &sig) {
            Ok(()) => Ok(()),
            Err(_) => Err(Error::Authentication),
        }
    }
}
