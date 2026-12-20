//! Authenticate many independent encrypted messages with one durable dual signature.

use crate::{
    Error, PAGE_COUNT, Result,
    device::{Device, Identity, Proof},
    envelope::Envelope,
};
use serde::{Deserialize, Serialize};
use sillok_core::policy::Scope;
use uuid::Uuid;

/// A batch may be split by relay pagination. The entire signed list of digests travels with each part.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    pub scope: Scope,
    pub signer: Uuid,
    #[serde(deserialize_with = "crate::transfer::page_items")]
    pub digests: Vec<[u8; 32]>,
    pub proof: Proof,
}

const CONTEXT: &str = "sillok v2 signed exchange object";

impl Checkpoint {
    /// Sign once on a replication worker, outside local task transactions.
    pub fn create(device: &Device, scope: Scope, objects: &[Envelope]) -> Result<Self> {
        match Self::measure(device, scope, objects) {
            Ok((checkpoint, _)) => Ok(checkpoint),
            Err(error) => Err(error),
        }
    }

    /// Count the canonical bytes already processed by the digest writer.
    pub(crate) fn measure(
        device: &Device,
        scope: Scope,
        objects: &[Envelope],
    ) -> Result<(Self, usize)> {
        if objects.is_empty() || objects.len() > PAGE_COUNT {
            return Err(Error::Limit);
        }
        let mut digests = Vec::with_capacity(objects.len());
        let mut total = 0usize;
        for object in objects {
            if object.header.scope != scope || object.header.device != device.id {
                return Err(Error::Scope);
            }
            let (hash, size) = match digest(object) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            total = total.saturating_add(size);
            digests.push(hash);
        }
        let proof = match device.attest("batch", &(scope, device.id, &digests)) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok((
            Self {
                scope,
                signer: device.id,
                digests,
                proof,
            },
            total,
        ))
    }

    /// Verify the batch once per authenticated signer before checking individual objects.
    pub fn verify(&self, identity: &Identity, scope: Scope) -> Result<()> {
        if self.signer != identity.device
            || self.scope != scope
            || self.digests.is_empty()
            || self.digests.len() > PAGE_COUNT
        {
            return Err(Error::Scope);
        }
        identity.verify_proof("batch", &(scope, self.signer, &self.digests), &self.proof)
    }

    /// The encrypted object includes header, nonce, ciphertext and author signature.
    pub fn covers(&self, object: &Envelope) -> Result<()> {
        let (hash, _) = match digest(object) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        self.check_digest(object, hash)
    }

    /// Return exactly the bytes covered by this digest. Storage and recovery
    /// can keep these bytes without running a second JSON serializer.
    pub fn covered_bytes(&self, object: &Envelope) -> Result<Vec<u8>> {
        let bytes = match serde_json::to_vec(object) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match self.check_digest(object, blake3::derive_key(CONTEXT, &bytes)) {
            Ok(()) => Ok(bytes),
            Err(error) => Err(error),
        }
    }

    fn check_digest(&self, object: &Envelope, hash: [u8; 32]) -> Result<()> {
        if self.scope != object.header.scope
            || self.signer != object.header.device
            || !self.digests.contains(&hash)
        {
            return Err(Error::Authentication);
        }
        Ok(())
    }
}

/// Hash the canonical representation of one sealed object with a domain-specific BLAKE3 context.
fn digest(object: &Envelope) -> Result<([u8; 32], usize)> {
    let mut hasher = blake3::Hasher::new_derive_key(CONTEXT);
    match serde_json::to_writer(&mut hasher, object) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok((*hasher.finalize().as_bytes(), hasher.count() as usize))
}
