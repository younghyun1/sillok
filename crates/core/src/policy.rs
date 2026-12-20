//! Archive rights and history boundaries. The relay verifies the class, clients verify the decrypted operation.

use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// A stream's key cannot be used across an archive or epoch change.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scope {
    pub archive: Uuid,
    pub stream: Uuid,
    pub epoch: i64,
}

/// Ordered by increasing authority.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Viewer,
    Participant,
    Editor,
    Owner,
}

/// Only the operation class is disclosed to the relay.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    Outcome,
    Edit,
    Membership,
}

impl Role {
    /// Assignment and correction ownership are additional client-side checks.
    pub const fn allows(self, class: Class) -> bool {
        match self {
            Self::Viewer => false,
            Self::Participant => matches!(class, Class::Outcome),
            Self::Editor => !matches!(class, Class::Membership),
            Self::Owner => true,
        }
    }
}

/// New items use a separate cohort so replies to older items remain private.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum History {
    Current,
    Full,
    New,
}

/// The expected stream transition. No prior epoch key for Current or New.
impl History {
    /// Reject grants that reuse the previous cohort or fail to advance its epoch.
    pub fn check(self, previous: Scope, next: Scope, past_keys: usize) -> Result<()> {
        if (self != Self::New && previous.archive != next.archive)
            || next.archive.is_nil()
            || next.stream.is_nil()
            || next.epoch <= 0
        {
            return Err(Error::Denied);
        }
        let same = previous.stream == next.stream;
        let rotated = same && previous.epoch.checked_add(1) == Some(next.epoch);
        let allowed = match self {
            Self::Current => rotated && past_keys == 0,
            Self::Full => rotated && past_keys > 0,
            Self::New => !same && next.epoch == 1 && past_keys == 0,
        };
        if allowed { Ok(()) } else { Err(Error::Denied) }
    }
}

/// Responsibility is evaluated against the effective assignment at the planned instant.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Assignment {
    #[default]
    Anyone,
    Member(Uuid),
    Each,
}

impl Assignment {
    /// Anyone and a single assignee share one completion key. Each uses separate keys.
    pub fn member(self, actor: Uuid) -> Result<Option<Uuid>> {
        match self {
            Self::Anyone => Ok(None),
            Self::Member(id) if id == actor => Ok(None),
            Self::Member(_) => Err(Error::Denied),
            Self::Each => Ok(Some(actor)),
        }
    }
}

/// Validate the last-owner invariant on the locked membership snapshot.
pub fn may_change_role(
    caller: Role,
    previous: Option<Role>,
    next: Option<Role>,
    owners: usize,
) -> bool {
    caller == Role::Owner
        && !(owners <= 1 && previous == Some(Role::Owner) && next != Some(Role::Owner))
}
