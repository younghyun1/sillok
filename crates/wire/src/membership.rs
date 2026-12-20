//! Dual-signed, hash-linked stream rosters. Access is scoped to individual authenticated devices.

use crate::{
    Error, Result, VERSION,
    baseline::Snapshot,
    device::{Device, Identity, Proof},
    grant::Grant,
};
use serde::{Deserialize, Serialize};
use sillok_core::policy::{Role, Scope};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

/// Bound public-key material and the cost of rekeying a small shared list.
pub const DEVICE_LIMIT: usize = 48;
pub const SNAPSHOT_LIMIT: usize = 16 * 1024 * 1024;

/// The first epoch and position delimit both historical access and the first acceptable cursor.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Member {
    pub account: Uuid,
    pub identity: Identity,
    pub role: Role,
    pub since: i64,
    pub after: i64,
    /// Start of this account's uninterrupted participation. All its devices share one slot.
    pub eligible_ms: i64,
}

/// A role change creates a fresh epoch even when no device leaves.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Roster {
    pub version: u16,
    pub scope: Scope,
    pub owner: Uuid,
    pub parent: Option<Scope>,
    pub previous: [u8; 32],
    pub position: i64,
    pub changed_ms: i64,
    pub members: Vec<Member>,
    pub baseline: Option<[u8; 32]>,
}

/// A roster is never authenticated against a signing key provided only by that same roster.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signed {
    pub roster: Roster,
    pub proof: Proof,
}

/// Encrypted snapshot is sent once. Device-specific grants are delivered separately.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rotation {
    pub membership: Signed,
    pub grants: Vec<Grant>,
    pub snapshot: Option<Snapshot>,
}

/// A domain-specific commitment used for pins and encrypted baseline checks.
pub fn digest(value: &impl Serialize) -> Result<[u8; 32]> {
    let mut hasher = blake3::Hasher::new_derive_key("sillok v2 membership object");
    match serde_json::to_writer(&mut hasher, value) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(*hasher.finalize().as_bytes())
}

impl Roster {
    /// Genesis is signed by its only member, who must own the authenticated enrolling device.
    pub fn root(scope: Scope, actor: Uuid, device: &Device) -> Self {
        Self {
            version: VERSION,
            scope,
            owner: device.id,
            parent: None,
            previous: [0; 32],
            position: 0,
            changed_ms: jiff::Timestamp::MIN.as_millisecond(),
            baseline: None,
            members: vec![Member {
                account: actor,
                identity: device.identity(),
                role: Role::Owner,
                since: 1,
                after: 0,
                eligible_ms: jiff::Timestamp::MIN.as_millisecond(),
            }],
        }
    }

    /// Select by both account and pinned device.
    pub fn member(&self, actor: Uuid, device: Uuid) -> Result<&Member> {
        match self
            .members
            .iter()
            .find(|m| m.account == actor && m.identity.device == device)
        {
            Some(member) => Ok(member),
            None => Err(Error::Scope),
        }
    }

    /// Enforce the same account role on every approved device. Owners cannot be omitted entirely.
    fn validate(&self) -> Result<()> {
        let scope = self.scope;
        if self.version != VERSION
            || scope.epoch <= 0
            || scope.archive.is_nil()
            || scope.stream.is_nil()
            || self.owner.is_nil()
            || self.position < 0
            || jiff::Timestamp::from_millisecond(self.changed_ms).is_err()
            || self.members.is_empty()
            || self.members.len() > DEVICE_LIMIT
        {
            return Err(Error::Scope);
        }
        let mut devices = BTreeSet::new();
        let mut roles = BTreeMap::new();
        let mut owner = false;
        for member in &self.members {
            if member.account.is_nil()
                || member.identity.device.is_nil()
                || !devices.insert(member.identity.device)
                || !(1..=scope.epoch).contains(&member.since)
                || !(0..=self.position).contains(&member.after)
                || member.role == Role::Owner && (member.since != 1 || member.after != 0)
                || member.eligible_ms > self.changed_ms
                || jiff::Timestamp::from_millisecond(member.eligible_ms).is_err()
                || member.identity.durable.len() != 2592
                || roles
                    .insert(member.account, (member.role, member.eligible_ms))
                    .is_some_and(|old| old != (member.role, member.eligible_ms))
            {
                return Err(Error::Scope);
            }
            match member.identity.recipient() {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            owner |= member.role == Role::Owner;
        }
        if !owner {
            return Err(Error::Scope);
        }
        Ok(())
    }
}

impl Signed {
    /// Sign an exact versioned policy. No content fields belong in this structure.
    pub fn create(roster: Roster, device: &Device) -> Result<Self> {
        match roster.validate() {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if roster.owner != device.id {
            return Err(Error::Scope);
        }
        let proof = match device.attest("roster", &roster) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self { roster, proof })
    }

    /// Persist the authenticated roster digest, independent of randomized signatures.
    pub fn pin(&self) -> Result<[u8; 32]> {
        digest(&self.roster)
    }

    /// Authenticate a checkpoint from a trusted device, invitation or recovery kit.
    pub fn verify(&self, owner: &Identity) -> Result<()> {
        match self.roster.validate() {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if self.roster.owner != owner.device {
            return Err(Error::Scope);
        }
        owner.verify_proof("roster", &self.roster, &self.proof)
    }

    /// Verify first enrollment against the account and device established through MFA.
    pub fn genesis(&self, actor: Uuid, owner: &Identity) -> Result<()> {
        match self.verify(owner) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let r = &self.roster;
        let member = match r.member(actor, owner.device) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if r.scope.epoch != 1
            || r.position != 0
            || r.changed_ms != jiff::Timestamp::MIN.as_millisecond()
            || r.members.len() != 1
            || r.previous != [0; 32]
            || r.parent.is_some()
            || r.baseline.is_some()
            || member.identity != *owner
            || member.role != Role::Owner
        {
            return Err(Error::Scope);
        }
        Ok(())
    }

    /// Existing devices require continuity, a current owner and the previous signed position.
    pub fn successor(&self, prior: &Signed, actor: Uuid, head: i64) -> Result<()> {
        let r = &self.roster;
        let before = &prior.roster;
        let signer = match before.member(actor, r.owner) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let pin = match prior.pin() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if signer.role != Role::Owner || r.previous != pin || r.parent != Some(before.scope) {
            return Err(Error::Scope);
        }
        match self.verify(&signer.identity) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if r.changed_ms < before.changed_ms {
            return Err(Error::Scope);
        }
        for member in &r.members {
            let expected = match before.members.iter().find(|m| m.account == member.account) {
                Some(old) if old.role != Role::Viewer || member.role == Role::Viewer => {
                    old.eligible_ms
                }
                _ => r.changed_ms,
            };
            if member.eligible_ms != expected {
                return Err(Error::Scope);
            }
        }
        if r.scope.stream != before.scope.stream {
            if r.scope.epoch != 1
                || r.position != 0
                || r.scope.archive == before.scope.archive
                || r.baseline.is_some()
            {
                return Err(Error::Scope);
            }
        } else if r.scope.archive != before.scope.archive
            || Some(r.scope.epoch) != before.scope.epoch.checked_add(1)
            || r.position != head
            || head < before.position
        {
            return Err(Error::Scope);
        }
        Ok(())
    }
}
