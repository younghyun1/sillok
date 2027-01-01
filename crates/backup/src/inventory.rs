//! Every revision is a complete, independently recoverable tree. Git shares unchanged ciphertext.
use crate::{
    envelope::MAX_SEALED,
    error::{Error, Result},
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sillok_wire::{
    backup::{Signer, Verifier},
    device::Proof,
    mirror::valid_id,
};

/// Stable signed format identifier, independent of the configured Git ref.
pub const BRANCH: &str = "sillok-server-v1";
pub const MAX_BLOCKS: usize = 8192;
pub const MAX_MANIFEST: usize = 3 * 1024 * 1024;
pub const MAX_TOTAL: u64 = 1536 * 1024 * 1024;
/// Version one stores slices of an already compressed dump. Version two compresses each slice.
pub const CURRENT: u8 = 2;

/// The keyed tag permits reuse without publishing plaintext hashes. The digest authenticates ciphertext.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Block {
    pub object: String,
    pub digest: String,
    pub tag: String,
    pub bytes: u32,
}

/// Keep the timestamp prefix separate so a routine pg_dump header change never churns the whole database.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inventory {
    pub version: u8,
    pub branch: String,
    pub parent: Option<String>,
    pub created: Timestamp,
    pub header: Block,
    pub body: Vec<Block>,
    pub account: Block,
    pub push: Option<Block>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signed {
    pub inventory: Inventory,
    pub proof: Proof,
}

impl Inventory {
    /// Deterministic ordering keeps the restore path free of repository-supplied file names.
    pub fn blocks(&self) -> impl Iterator<Item = &Block> {
        std::iter::once(&self.header)
            .chain(&self.body)
            .chain([&self.account])
            .chain(self.push.iter())
    }

    /// Recheck all bounds even when loading a trusted, previously published revision.
    pub fn validate(&self) -> Result<()> {
        if !matches!(self.version, 1 | CURRENT)
            || self.branch != BRANCH
            || self.body.is_empty()
            || self.body.len() > MAX_BLOCKS
            || self.parent.as_deref().is_some_and(|id| !valid_id(id))
        {
            return Err(Error::Integrity);
        }
        let mut total = 0_u64;
        for part in self.blocks() {
            if !valid_id(&part.object)
                || part.bytes == 0
                || part.bytes as usize > MAX_SEALED
                || [part.tag.as_str(), part.digest.as_str()]
                    .iter()
                    .any(|v| v.len() != 64 || !valid_id(v))
            {
                return Err(Error::Integrity);
            }
            total += u64::from(part.bytes);
        }
        if total > MAX_TOTAL {
            return Err(Error::Limit);
        }
        Ok(())
    }

    /// A fresh signer must pass the independent verifier before publishing any new revision.
    pub fn sign(self, signer: &Signer, verifier: &Verifier) -> Result<(Self, Vec<u8>)> {
        match self.validate() {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        let proof = match signer.sign(&self) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if verifier.check(&self, &proof).is_err() {
            return Err(Error::Integrity);
        }
        let signed = Signed {
            inventory: self,
            proof,
        };
        match serde_json::to_vec(&signed) {
            Ok(value) if value.len() <= MAX_MANIFEST => Ok((signed.inventory, value)),
            _ => Err(Error::Limit),
        }
    }

    /// No instruction from Git is interpreted until both signatures pass.
    pub fn read(data: &[u8], pin: &Verifier) -> Result<Self> {
        if data.len() > MAX_MANIFEST {
            return Err(Error::Limit);
        }
        let signed: Signed = match serde_json::from_slice(data) {
            Ok(value) => value,
            Err(_) => return Err(Error::Integrity),
        };
        if pin.check(&signed.inventory, &signed.proof).is_err() {
            return Err(Error::Integrity);
        }
        match signed.inventory.validate() {
            Ok(()) => Ok(signed.inventory),
            Err(error) => Err(error),
        }
    }

    /// Name only regular blobs, never paths that a checkout could interpret.
    pub fn listing(&self, manifest: &str) -> String {
        use std::fmt::Write;
        let mut tree = String::with_capacity((self.body.len() + 4) * 84);
        for (n, part) in self.blocks().enumerate() {
            let _written = writeln!(tree, "100644 blob {}\tb{n:05}", part.object);
        }
        tree.push_str("100644 blob ");
        tree.push_str(manifest);
        tree.push_str("\tinventory\n");
        tree
    }
}
