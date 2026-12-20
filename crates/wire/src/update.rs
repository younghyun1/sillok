//! Offline update verification. Publisher keys come from the installed trust root, never the feed.

use crate::{
    Error, Result, VERSION,
    device::{Identity, Proof},
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::io::Read;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Release {
    pub format: u16,
    pub sequence: u64,
    pub target: String,
    pub version: String,
    pub expires: Timestamp,
    pub size: u64,
    pub digest: [u8; 32],
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedRelease {
    pub release: Release,
    pub proof: Proof,
}

impl SignedRelease {
    /// Require both publisher signatures, an increasing counter and a hash over the exact bytes to install.
    pub fn verify(
        &self,
        publisher: &Identity,
        minimum: u64,
        target: &str,
        now: Timestamp,
        mut input: impl Read,
    ) -> Result<u64> {
        let release = &self.release;
        if release.format != VERSION
            || release.sequence <= minimum
            || release.target != target
            || release.expires <= now
        {
            return Err(Error::Version);
        }
        if release.size == 0 || release.size > 2_147_483_648 {
            return Err(Error::Limit);
        }
        match publisher.verify_proof("software-update", release, &self.proof) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let mut hasher = blake3::Hasher::new();
        let mut limited = (&mut input).take(release.size + 1);
        match std::io::copy(&mut limited, &mut hasher) {
            Ok(count)
                if count == release.size && *hasher.finalize().as_bytes() == release.digest =>
            {
                Ok(release.sequence)
            }
            Ok(_) | Err(_) => Err(Error::Authentication),
        }
    }
}
