//! Bounded change pages and monotonically committed delivery receipts.

use crate::{Error, OBJECT_LIMIT, PAGE_COUNT, PAGE_LIMIT, Result, envelope::Envelope};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// A restore changes the generation, forcing reconciliation even if positions overlap.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor {
    pub generation: Uuid,
    pub position: i64,
}

/// The only information carried by a live invalidation.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hint {
    pub stream: Uuid,
    pub head: Cursor,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    pub generation: Uuid,
    #[serde(deserialize_with = "crate::transfer::page_items")]
    pub changes: Vec<Envelope>,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    pub operation: Uuid,
    pub position: i64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Page {
    pub after: Cursor,
    pub head: i64,
    pub changes: Vec<Envelope>,
}

impl Batch {
    /// A single oversized legacy record uses the separately limited one-object route.
    pub fn validate(&self, size: usize, large: bool) -> Result<()> {
        if self.changes.is_empty()
            || self.changes.len() > PAGE_COUNT
            || (large && (self.changes.len() != 1 || size > OBJECT_LIMIT))
            || (!large && size > PAGE_LIMIT)
        {
            return Err(Error::Limit);
        }
        Ok(())
    }
}

impl Page {
    /// Never advance a local cursor over a gap or across a restored server generation.
    pub fn next(&self, expected: Cursor) -> Result<Cursor> {
        if self.after != expected || self.changes.len() > PAGE_COUNT || self.after.position < 0 {
            return Err(Error::Scope);
        }
        let position = match self.after.position.checked_add(self.changes.len() as i64) {
            Some(pos) if pos <= self.head && (pos == self.head || !self.changes.is_empty()) => pos,
            _ => return Err(Error::Invalid),
        };
        Ok(Cursor {
            generation: self.after.generation,
            position,
        })
    }
}

/// The live service has exclusive authority over membership.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Failure {
    Offline,
    RateLimited,
    Revoked,
    Authentication,
    Integrity,
    Incompatible,
}

impl Failure {
    /// Stale memberships, revoked credentials and integrity failures never authorize Git.
    pub fn git_fallback(self, private: bool, outage_seconds: u64) -> bool {
        private && self == Self::Offline && outage_seconds >= 60
    }
}
