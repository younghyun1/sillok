//! Network requests are sent only to the unlocked trusted owner. No transport secret is returned.

use serde::{Deserialize, Serialize};
use sillok_core::policy::{History, Role, Scope};
use sillok_wire::{directory::Address, protocol::Cursor};
use uuid::Uuid;

/// Changes to membership always require explicit device and archive identities.
#[derive(Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Control {
    Connect {
        origin: String,
        strict: bool,
        invite: Option<String>,
    },
    Cancel,
    MobileConnect {
        origin: String,
        strict: bool,
        invite: Option<String>,
    },
    Callback {
        url: String,
    },
    Standby {
        paused: bool,
    },
    CatchUp,
    Sync,
    Transport {
        quic: bool,
    },
    Publish {
        archive: Uuid,
    },
    Contact {
        address: Address,
    },
    InviteAccount {
        subject: Option<String>,
    },
    Invite {
        archive: Uuid,
        address: Address,
        fingerprint: String,
        role: Role,
        history: History,
    },
    Access {
        archive: Uuid,
        epoch: i64,
        account: Uuid,
        role: Role,
        transfer: bool,
    },
    Remove {
        archive: Uuid,
        address: Address,
    },
    Rotate {
        archive: Uuid,
    },
    Accept {
        stream: Uuid,
        issuer: String,
        pin: String,
        name: String,
        kind: Kind,
    },
    Inventory,
    Retire {
        archive: Uuid,
        epoch: i64,
        devices: Vec<Uuid>,
    },
    Revoke {
        device: Uuid,
    },
    Git {
        archive: Uuid,
        remote: Option<String>,
    },
    SyncGit {
        archive: Uuid,
    },
    Push {
        registration: Option<sillok_wire::push::Registration>,
    },
    SignOut,
}

/// A fresh Work or Personal slot may be bound only to a full-history own-account invitation.
#[derive(Serialize, Deserialize, Copy, Clone, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Work,
    Personal,
    Private,
    Shared,
}

impl Kind {
    /// Closed labels match the database constraint.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Work => "work",
            Self::Personal => "personal",
            Self::Private => "private",
            Self::Shared => "shared",
        }
    }
}

/// User-visible metadata is computed locally, including while offline.
#[derive(Serialize, Deserialize)]
pub struct Connections {
    pub origin: Option<String>,
    pub signed_in: bool,
    pub online: bool,
    pub strict: bool,
    pub quic: bool,
    pub active_quic: bool,
    /// Runtime route only. The filesystem path never leaves the helper.
    #[serde(default)]
    pub local_relay: bool,
    pub error: Option<String>,
    pub fingerprint: String,
    pub archives: Vec<Destination>,
    pub invitations: Vec<Offer>,
    /// Built-in archives that are still eligible for an incoming invitation.
    #[serde(default)]
    pub empty: Vec<Uuid>,
}

#[derive(Serialize, Deserialize)]
pub struct Destination {
    pub scope: Scope,
    pub pin: String,
    pub service: Option<Cursor>,
    pub queued: i64,
    pub isolated: i64,
    pub acknowledged: i64,
    pub devices: i64,
    pub applied: i64,
    pub last_ms: Option<i64>,
    pub error: Option<String>,
    pub git: Option<String>,
    pub git_last_ms: Option<i64>,
    pub git_pending: i64,
    pub git_error: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub struct Offer {
    pub scope: Scope,
    pub id: Uuid,
    pub issuer: Address,
    pub fingerprint: String,
    pub pin: String,
    pub role: Role,
    pub history: History,
    pub expires_ms: i64,
}

#[derive(Serialize, Deserialize)]
pub struct Peer {
    /// Present only for the device that signed the current membership.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issued: Option<i64>,
    pub address: Address,
    pub role: Role,
    pub fingerprint: String,
    pub since: i64,
    pub after: i64,
}

/// Callers should compare these fingerprints and pins over an independent authenticated channel.
#[derive(Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case", deny_unknown_fields)]
pub enum Response {
    Browser {
        url: String,
    },
    Contact {
        address: Address,
        fingerprint: String,
    },
    Inventory {
        inventory: sillok_wire::directory::Inventory,
    },
    Enrollment {
        token: String,
    },
    Published {
        scope: Scope,
        pin: String,
    },
    Done,
}
