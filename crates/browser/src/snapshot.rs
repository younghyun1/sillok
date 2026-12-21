//! Versioned browser snapshot format. Neither content nor plaintext digests cross the worker boundary.
use crate::error::{Error, Result};
use serde::{Deserialize, Serialize};
use sillok::vault::browser_limits::{BLOCK_BYTES as BLOCK, MAX_IMAGE, PAGE_BYTES};
use sillok_wire::{box_key::Ciphertext, local::Header};
use uuid::Uuid;

/// Keep the original block context so an expanded vault can reuse unchanged ciphertext.
pub(crate) const VERSION: u8 = 1;
pub(crate) const PACKED: u8 = 2;
pub(crate) const ORIGINAL_MAX: usize = 32 * 1024 * 1024;
const DIGEST: usize = 32;
const PREFIX: usize = size_of::<u32>();
pub(crate) const PACKED_LIMIT: usize = PREFIX + MAX_IMAGE.div_ceil(BLOCK) * DIGEST;
pub(crate) const ROOT_LIMIT: usize = 1536 * 1024;
const _: () = assert!(PACKED_LIMIT <= sillok_wire::OBJECT_LIMIT);
const _: () = assert!(MAX_IMAGE <= u32::MAX as usize);

/// Block digests and SQLite length are themselves encrypted. No task identifier or plaintext hash is public.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    pub len: usize,
    pub hashes: Vec<[u8; 32]>,
}

impl Manifest {
    /// The old JSON hash array outgrows the wire limit before the database reaches its cap.
    /// Above the original capacity, store a little-endian byte length and fixed-width hashes.
    pub fn encode(&self) -> Result<(u8, Vec<u8>)> {
        if self.len <= ORIGINAL_MAX {
            return match serde_json::to_vec(self) {
                Ok(bytes) => Ok((VERSION, bytes)),
                Err(error) => Err(error.into()),
            };
        }
        if self.len > MAX_IMAGE || self.hashes.len() != self.len.div_ceil(BLOCK) {
            return Err(Error::Limit);
        }
        let mut out = Vec::with_capacity(PREFIX + self.hashes.len() * DIGEST);
        out.extend_from_slice(&(self.len as u32).to_le_bytes());
        out.extend_from_slice(self.hashes.as_flattened());
        Ok((PACKED, out))
    }

    /// Only called after authenticating the format, revision, header and encrypted contents.
    pub fn decode(version: u8, bytes: &[u8]) -> Result<Self> {
        let result = match version {
            VERSION => {
                let legacy: Self = match serde_json::from_slice(bytes) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                if legacy.len > ORIGINAL_MAX {
                    return Err(Error::Limit);
                }
                legacy
            }
            PACKED => {
                let Some((prefix, data)) = bytes.split_first_chunk::<PREFIX>() else {
                    return Err(Error::Storage);
                };
                let len = u32::from_le_bytes(*prefix) as usize;
                let (hashes, trailing) = data.as_chunks::<DIGEST>();
                if len <= ORIGINAL_MAX
                    || len > MAX_IMAGE
                    || !trailing.is_empty()
                    || hashes.len() != len.div_ceil(BLOCK)
                {
                    return Err(Error::Storage);
                }
                Self {
                    len,
                    hashes: hashes.to_vec(),
                }
            }
            _ => return Err(Error::Storage),
        };
        if result.len == 0
            || !result.len.is_multiple_of(PAGE_BYTES)
            || result.hashes.len() != result.len.div_ceil(BLOCK)
        {
            return Err(Error::Storage);
        }
        Ok(result)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Root {
    pub version: u8,
    pub revision: Uuid,
    pub header: Header,
    pub sealed: Ciphertext,
}

/// Repeated saves for the same root have no effect. Stale writers cannot publish a valid delta.
#[derive(Serialize)]
pub(crate) struct Delta<'a> {
    pub base: Option<Uuid>,
    pub root: Descriptor<'a>,
    pub total: usize,
    /// The worker streams the ciphertext for these slots within the same IndexedDB transaction.
    pub blocks: &'a [usize],
}

#[derive(Serialize)]
pub(crate) struct Descriptor<'a> {
    pub version: u8,
    pub revision: Uuid,
    pub header: &'a Header,
    pub sealed: Ciphertext,
}
