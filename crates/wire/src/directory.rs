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
