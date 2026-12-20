//! An offline owner binds a new relay generation to an ordered set of existing ciphertexts.

use crate::{
    Error, Result, VERSION,
    device::{Device, Proof},
    membership::Signed,
};
use serde::{Deserialize, Serialize};
use sillok_core::policy::{Role, Scope};
use uuid::Uuid;

/// Challenges come only from a stopped service's maintenance command. They confer no access.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Challenge {
    pub scope: Scope,
    pub pin: [u8; 32],
    pub previous: Uuid,
    pub generation: Uuid,
    pub restored: i64,
}

/// A commitment can be resumed at a member's authorized history boundary.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Mark {
    pub position: i64,
    pub digest: [u8; 32],
}

impl Mark {
    /// Positions are one-based. Hashes cover complete canonical signed envelopes.
    pub fn push(&mut self, position: i64, hash: &[u8]) -> Result<()> {
        if self.position.checked_add(1) != Some(position) || position <= 0 || hash.len() != 32 {
            return Err(Error::Scope);
        }
        let mut h = blake3::Hasher::new_derive_key("sillok v2 ordered relay restoration");
        h.update(&self.digest)
            .update(&position.to_be_bytes())
            .update(hash);
        self.digest = *h.finalize().as_bytes();
        self.position = position;
        Ok(())
    }
}

/// Only public cut positions from the already signed roster may be included.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub version: u16,
    pub challenge: Challenge,
    pub account: Uuid,
    pub device: Uuid,
    pub starts: Vec<Mark>,
    pub end: Mark,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Restoration {
    pub record: Record,
    proof: Proof,
}

impl Record {
    /// Verify the pinned roster and require an owner with the complete history.
    fn owner<'a>(&self, roster: &'a Signed) -> Result<&'a crate::device::Identity> {
        let c = self.challenge;
        let pin = match roster.pin() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let doc = &roster.roster;
        if self.version != VERSION
            || doc.scope != c.scope
            || c.pin != pin
            || c.previous.is_nil()
            || c.generation.is_nil()
            || c.previous == c.generation
            || c.restored < doc.position
            || self.end.position < c.restored
            || self.starts.len() > doc.members.len() + 1
            || self.starts.first() != Some(&Mark::default())
            || self
                .starts
                .windows(2)
                .any(|pair| pair[0].position >= pair[1].position)
            || self.starts.iter().any(|mark| mark.position > c.restored)
            || doc
                .members
                .iter()
                .any(|peer| self.start(peer.after).is_none())
        {
            return Err(Error::Scope);
        }
        let owner = match doc.member(self.account, self.device) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if owner.role != Role::Owner || owner.after != 0 {
            return Err(Error::Scope);
        }
        Ok(&owner.identity)
    }

    pub fn start(&self, after: i64) -> Option<Mark> {
        self.starts.iter().find(|p| p.position == after).copied()
    }

    /// The issuer must have independently pinned the same roster as the database operator.
    pub fn approve(self, doc: &Signed, signer: &Device) -> Result<Restoration> {
        let identity = match self.owner(doc) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if *identity != signer.identity() {
            return Err(Error::Scope);
        }
        let proof = match signer.attest("relay-restoration", &self) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Restoration {
            record: self,
            proof,
        })
    }
}

impl Restoration {
    /// Callers also compare the roster digest with their own durable local pin.
    pub fn verify(&self, doc: &Signed) -> Result<()> {
        let owner = match self.record.owner(doc) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        owner.verify_proof("relay-restoration", &self.record, &self.proof)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn skip_duplicate_and_truncation_are_rejected() -> Result<()> {
        let mut entry = Mark::default();
        assert!(entry.push(2, &[0; 32]).is_err());
        assert!(entry.push(1, &[1; 31]).is_err());
        match entry.push(1, &[1; 32]) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        assert!(entry.push(1, &[1; 32]).is_err());
        let first = entry;
        match entry.push(2, &[2; 32]) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let mut other = first;
        match other.push(2, &[3; 32]) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        assert_ne!(entry, other);
        Ok(())
    }
}
