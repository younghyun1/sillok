//! Bounded account discovery, invitation delivery and stream heads.

use crate::{
    baseline::Snapshot, device::Identity, grant::Grant, membership::Signed, protocol::Cursor,
};
use serde::{Deserialize, Serialize};
use sillok_core::policy::{Role, Scope};
use uuid::Uuid;

/// Public identity lookup requires both identifiers, never a name search.
#[derive(Debug, Serialize, Deserialize, Copy, Clone)]
#[serde(deny_unknown_fields)]
pub struct Address {
    pub account: Uuid,
    pub device: Uuid,
}

/// Approval requires verifying the fingerprint via a trusted channel.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contact {
    pub account: Uuid,
    pub identity: Identity,
}

/// The current authorization head contains no plaintext archive label.
#[derive(Debug, Serialize, Deserialize, Copy, Clone)]
#[serde(deny_unknown_fields)]
pub struct Head {
    pub scope: Scope,
    pub cursor: Cursor,
    pub pin: [u8; 32],
    pub role: Role,
    pub after: i64,
    pub since: i64,
    /// The first key parcel remains redeemable across unrelated subsequent rotations.
    pub joined: i64,
    pub accepted: bool,
    pub acknowledged: i64,
    /// An owner must remove retired keys before further publication.
    pub blocked: bool,
}

/// A returning device can replay every authorized signed membership transition in order.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Admission {
    pub membership: Signed,
    pub issuer: Contact,
    pub grant: Option<Grant>,
    pub snapshot: Option<Snapshot>,
}

/// Activation of an invitation is one-use, scoped and bound to the authenticated recipient.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Accept {
    pub id: Uuid,
    pub scope: Scope,
    pub pin: [u8; 32],
}

/// Aggregate receipts are distinct from notification delivery.
#[derive(Debug, Serialize, Deserialize)]
pub struct ReceiptState {
    pub position: i64,
    pub devices: i64,
    pub applied: i64,
}
/// An incomplete or malformed list can never be used to withdraw a previously visible archive.
pub fn validate(heads: &[Head]) -> crate::Result<()> {
    let mut ids = std::collections::BTreeSet::new();
    let mut streams = std::collections::BTreeSet::new();
    if heads.len() > 256 {
        return Err(crate::Error::Scope);
    }
    for head in heads {
        if head.scope.archive.is_nil()
            || head.scope.stream.is_nil()
            || !ids.insert(head.scope.archive)
            || !streams.insert(head.scope.stream)
            || head.scope.epoch < 1
            || head.cursor.position < head.after
            || head.after < 0
            || head.cursor.generation.is_nil()
            || head.joined > head.scope.epoch
            || head.since < 1
            || head.joined < head.since
        {
            return Err(crate::Error::Scope);
        }
    }
    Ok(())
}
/// Signed-in accounts may inspect the public identities of their own installations, even before pairing.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Installation {
    pub device: Uuid,
    pub fingerprint: String,
    pub created_ms: i64,
}

/// A hold names a device already in the local signed roster. The relay cannot authorize its removal.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hold {
    pub stream: Uuid,
    pub device: Uuid,
}

/// Freshly fetched, never cached as a root of trust.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inventory {
    pub devices: Vec<Installation>,
    pub holds: Vec<Hold>,
}

impl Inventory {
    /// Reject a malformed directory before it can be used to construct a confirmation.
    pub fn validate(&self, current: Uuid) -> crate::Result<()> {
        let mut ids = std::collections::BTreeSet::new();
        let mut entries = std::collections::BTreeSet::new();
        if self.devices.len() > 48
            || self.holds.len() > 256 * crate::membership::DEVICE_LIMIT
            || self.devices.iter().any(|d| {
                d.device.is_nil()
                    || !ids.insert(d.device)
                    || d.fingerprint.len() != 64
                    || !d
                        .fingerprint
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            })
            || !ids.contains(&current)
            || self.holds.iter().any(|h| {
                h.device.is_nil()
                    || h.stream.is_nil()
                    || ids.contains(&h.device)
                    || !entries.insert((h.stream, h.device))
            })
        {
            return Err(crate::Error::Scope);
        }
        Ok(())
    }
}
