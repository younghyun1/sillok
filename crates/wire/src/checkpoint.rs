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
    pub digests: Vec<[u8; 32]>,
    pub proof: Proof,
}

impl Checkpoint {
    /// Sign once on a replication worker, outside local task transactions.
    pub fn create(device: &Device, scope: Scope, objects: &[Envelope]) -> Result<Self> {
        if objects.is_empty() || objects.len() > PAGE_COUNT {
            return Err(Error::Limit);
        }
        let mut digests = Vec::with_capacity(objects.len());
        for object in objects {
            if object.header.scope != scope || object.header.device != device.id {
                return Err(Error::Scope);
            }
            let hash = match digest(object) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            digests.push(hash);
        }
        let proof = match device.attest("batch", &(scope, device.id, &digests)) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self {
            scope,
            signer: device.id,
            digests,
            proof,
        })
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
        let hash = match digest(object) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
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
fn digest(object: &Envelope) -> Result<[u8; 32]> {
    let mut hasher = blake3::Hasher::new_derive_key("sillok v2 signed exchange object");
    match serde_json::to_writer(&mut hasher, object) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(*hasher.finalize().as_bytes())
}
