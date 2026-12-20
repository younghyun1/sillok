//! Device authorship and hybrid age recipient keys. Only public material crosses enrollment.

use crate::durable;
use crate::{
    Error, Result,
    box_key::{Key, bytes},
};
use age::{pq, secrecy::ExposeSecret};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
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
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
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
    long_term: Key,
    public: Vec<u8>,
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
        let long_term = match Key::read(pq) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let public = match durable::public(&long_term) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self {
            id,
            signing: SigningKey::from_bytes(ed),
            long_term,
            public,
            receiver,
        })
    }

    /// Pass secret borrows directly to a persistence transaction.
    pub fn persist<T>(&self, save: impl FnOnce(&[u8], &[u8], &str) -> T) -> T {
        let secret = self.receiver.to_string();
        save(
            self.signing.as_bytes(),
            self.long_term.expose(),
            secret.expose_secret(),
        )
    }

    /// Encode the public identity for an invitation or QR comparison.
    pub fn identity(&self) -> Identity {
        Identity {
            device: self.id,
            verify: self.signing.verifying_key().to_bytes(),
            durable: self.public.to_owned(),
            recipient: self.receiver.to_public().to_string(),
        }
    }

    /// Sign only domain-prefixed canonical transcripts.
    pub(crate) fn sign(&self, data: &[u8]) -> Result<Vec<u8>> {
        sign_ed(&self.signing, data)
    }

    /// Sign a checkpoint or manifest. Requiring both proofs prevents stripping either.
    pub fn attest(&self, domain: &str, body: &impl Serialize) -> Result<Proof> {
        Proof::issue(&self.signing, &self.long_term, domain, body)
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
        verify_ed(&self.verify, data, sig)
    }

    /// Verify both signatures using this independently trusted identity.
    pub fn verify_proof(&self, domain: &str, body: &impl Serialize, proof: &Proof) -> Result<()> {
        proof.verify(&self.verify, &self.durable, domain, body)
    }
}

/// Only used for domain-prefixed transcripts.
fn sign_ed(signing: &SigningKey, data: &[u8]) -> Result<Vec<u8>> {
    let result: std::result::Result<Signature, _> = signing.try_sign(data);
    match result {
        Ok(value) => Ok(value.to_bytes().to_vec()),
        Err(_) => Err(Error::Authentication),
    }
}

/// Require strict verification for both short-lived and long-lived proofs.
fn verify_ed(public: &[u8; 32], data: &[u8], sig: &[u8]) -> Result<()> {
    let key = match VerifyingKey::from_bytes(public) {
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

impl Proof {
    /// Publisher seeds are independent of device identities. Both use exactly the same transcript format.
    pub(crate) fn issue(
        signer: &SigningKey,
        long_term: &Key,
        domain: &str,
        body: &impl Serialize,
    ) -> Result<Self> {
        let message = match serde_json::to_vec(&("sillok-v2-ed25519-ml-dsa-87", domain, body)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let ed = match sign_ed(signer, &message) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let pq = match durable::sign(long_term, &message) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self { ed, pq })
    }

    /// Both signatures cover the same bytes, including domain and suite.
    pub(crate) fn verify(
        &self,
        public: &[u8; 32],
        durable: &[u8],
        domain: &str,
        body: &impl Serialize,
    ) -> Result<()> {
        let message = match serde_json::to_vec(&("sillok-v2-ed25519-ml-dsa-87", domain, body)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match verify_ed(public, &message, &self.ed) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        durable::verify(durable, &message, &self.pq)
    }
}
