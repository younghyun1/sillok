//! Detached signatures. Both publisher keys come from a trusted local pin outside the update channel.
use crate::{
    Error, Result, VERSION,
    device::Proof,
    publisher::{Signer, Trust},
};
use jiff::Timestamp;
use semver::Version;
use serde::{Deserialize, Serialize};
use std::io::Read;

/// A bounded desktop or mobile artifact can be verified without loading the executable into memory.
pub const MAX_SIZE: u64 = 2_147_483_648;
const VALIDITY: i64 = 31 * 24 * 60 * 60;

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Release {
    format: u16,
    pub sequence: u64,
    pub target: String,
    pub version: Version,
    pub expires: Timestamp,
    pub size: u64,
    pub digest: [u8; 32],
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedRelease {
    pub release: Release,
    proof: Proof,
}

impl Release {
    /// A sequence cannot be reused, even across key rotations.
    fn check(&self, minimum: u64, target: &str, now: Timestamp) -> Result<()> {
        if self.format != VERSION
            || self.sequence <= minimum
            || self.target != target
            || self.expires <= now
            || self.expires.as_second().saturating_sub(now.as_second()) > VALIDITY
            || self.version.to_string().len() > 64
            || target.len() > 64
            || target.is_empty()
            || !target
                .bytes()
                .all(|b| b == b'-' || b == b'_' || b.is_ascii_alphanumeric())
        {
            return Err(Error::Version);
        }
        if self.size == 0 || self.size > MAX_SIZE {
            return Err(Error::Limit);
        }
        Ok(())
    }

    /// Streams are bounded even if an input keeps growing while being read.
    fn hash(input: impl Read, maximum: u64) -> Result<(u64, [u8; 32])> {
        let mut digest = blake3::Hasher::new();
        let mut reader = input.take(maximum.saturating_add(1));
        match std::io::copy(&mut reader, &mut digest) {
            Ok(n) if n <= maximum => Ok((n, *digest.finalize().as_bytes())),
            Ok(_) => Err(Error::Limit),
            Err(_) => Err(Error::Authentication),
        }
    }
}

impl SignedRelease {
    /// Two offline hosts independently compute the same manifest from their own copy of the artifact.
    pub fn sign(
        signer: &Signer,
        target: String,
        sequence: u64,
        version: Version,
        expires: Timestamp,
        now: Timestamp,
        input: impl Read,
    ) -> Result<Self> {
        let (size, digest) = match Release::hash(input, MAX_SIZE) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let release = Release {
            format: VERSION,
            sequence,
            target,
            version,
            expires,
            size,
            digest,
        };
        match release.check(0, &release.target, now) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let proof = match signer.approve(&release) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self { release, proof })
    }

    /// Authenticate metadata before allocating space for a package or selecting an output path.
    pub fn authorize(
        &self,
        review: &Self,
        trust: &Trust,
        minimum: u64,
        target: &str,
        now: Timestamp,
    ) -> Result<()> {
        match self.release.check(minimum, target, now) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if self.release != review.release {
            return Err(Error::Authentication);
        }
        match trust.pin() {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match trust.publisher.check(&self.release, &self.proof) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        trust.reviewer.check(&review.release, &review.proof)
    }

    /// Verify the exact private staging file immediately before publishing its pointer.
    pub fn verify(
        &self,
        review: &Self,
        trust: &Trust,
        minimum: u64,
        target: &str,
        now: Timestamp,
        input: impl Read,
    ) -> Result<u64> {
        match self.authorize(review, trust, minimum, target, now) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let result = match Release::hash(input, self.release.size) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if result != (self.release.size, self.release.digest) {
            return Err(Error::Authentication);
        }
        Ok(self.release.sequence)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::publisher::Signer;

    #[test]
    fn separate_keys_and_identical_bytes_are_required() -> Result<()> {
        let now = Timestamp::UNIX_EPOCH;
        let expires = match Timestamp::from_second(3600) {
            Ok(value) => value,
            Err(_) => return Err(Error::Version),
        };
        let a = match Signer::generate() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let b = match Signer::generate() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let publisher = match a.public() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let reviewer = match b.public() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let trust = Trust {
            publisher,
            reviewer,
        };
        let artifact = b"installer";
        let issue = |signer: &Signer| {
            SignedRelease::sign(
                signer,
                "linux".into(),
                42,
                Version::new(2, 0, 1),
                expires,
                now,
                &artifact[..],
            )
        };
        let release = match issue(&a) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let review = match issue(&b) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let check = |peer: &SignedRelease, minimum, target, at, input: &[u8]| {
            release.verify(peer, &trust, minimum, target, at, input)
        };
        assert_eq!(check(&review, 41, "linux", now, artifact).ok(), Some(42));
        assert!(check(&release, 41, "linux", now, artifact).is_err());
        assert!(check(&review, 42, "linux", now, artifact).is_err());
        assert!(check(&review, 41, "windows", now, artifact).is_err());
        assert!(check(&review, 41, "linux", expires, artifact).is_err());
        for bad in [&b"installe"[..], b"INSTALLER", b"installer!"] {
            assert!(check(&review, 41, "linux", now, bad).is_err());
        }
        let publisher = match a.public() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let reviewer = match a.public() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert!(
            Trust {
                publisher,
                reviewer
            }
            .pin()
            .is_err()
        );
        Ok(())
    }
}
