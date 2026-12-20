//! Authenticated upload groups and bounded, independently verifiable download slices.

use crate::{
    Error, OBJECT_LIMIT, PAGE_COUNT, PAGE_LIMIT, Result,
    checkpoint::Checkpoint,
    device::Identity,
    envelope::Envelope,
    protocol::{Batch, Cursor, Receipt},
};
use serde::{Deserialize, Serialize};
use sillok_core::policy::{Role, Scope};
use uuid::Uuid;

/// The entire batch is signed once by the writer using both long-lived algorithms.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Upload {
    pub batch: Batch,
    pub checkpoint: Checkpoint,
}

impl Upload {
    /// Verify both signatures, every ciphertext digest and the claimed operation class before storage.
    pub fn verify(
        &self,
        identity: &Identity,
        scope: Scope,
        role: Role,
        size: usize,
        large: bool,
    ) -> Result<()> {
        match self.batch.validate(size, large) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if self.batch.generation.is_nil()
            || self.batch.changes.len() != self.checkpoint.digests.len()
        {
            return Err(Error::Scope);
        }
        match self.checkpoint.verify(identity, scope) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let mut ids = std::collections::BTreeSet::new();
        for change in &self.batch.changes {
            if !ids.insert(change.header.operation) {
                return Err(Error::Invalid);
            }
            match change.verify(identity, scope, role) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            match self.checkpoint.covers(change) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

/// Receipt positions are assigned in transaction order and can be repeated safely after a retry.
#[derive(Debug, Serialize, Deserialize)]
pub struct Accepted {
    pub cursor: Cursor,
    pub receipts: Vec<Receipt>,
}

/// A page is limited by bytes as well as item count. Each row references its signed batch.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delivery {
    pub after: Cursor,
    pub head: i64,
    pub entries: Vec<Delivered>,
    pub proofs: Vec<Checkpoint>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delivered {
    pub position: i64,
    pub proof: u16,
    pub object: Envelope,
}

impl Delivery {
    /// Verify all contiguous positions before opening any event. A response cannot skip a gap.
    pub fn next(&self, expected: Cursor, size: usize) -> Result<Cursor> {
        if self.after != expected
            || expected.position < 0
            || self.head < expected.position
            || self.entries.len() > PAGE_COUNT
            || self.proofs.len() > self.entries.len()
            || size
                > if self.entries.len() <= 1 {
                    OBJECT_LIMIT
                } else {
                    PAGE_LIMIT
                }
            || self.entries.is_empty() && expected.position != self.head
        {
            return Err(Error::Scope);
        }
        let mut next = expected;
        let mut used = [false; PAGE_COUNT];
        for row in &self.entries {
            next.position = match next.position.checked_add(1) {
                Some(value) => value,
                None => return Err(Error::Limit),
            };
            let index = usize::from(row.proof);
            if row.position != next.position
                || row.position > self.head
                || index >= self.proofs.len()
            {
                return Err(Error::Scope);
            }
            used[index] = true;
            match self.proofs[index].covers(&row.object) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        if used[..self.proofs.len()].contains(&false) {
            return Err(Error::Invalid);
        }
        Ok(next)
    }
}

/// A subscriber receives only hints after presenting its durable cursors.
#[derive(Debug, Copy, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Follow {
    pub stream: Uuid,
    pub cursor: Cursor,
}

/// A compact set of control messages. No plaintext data or session token appears in a URL.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    rename_all = "snake_case",
    tag = "type",
    content = "data",
    deny_unknown_fields
)]
pub enum Notice {
    Ready,
    Changed(crate::protocol::Hint),
    /// One or more peers durably applied new data. No identity is exposed.
    Applied(Uuid),
    Reconcile,
    Revoked,
    Expired,
}

/// A download request carries the captured high-water position across pages.
#[derive(Debug, Copy, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Range {
    pub generation: Uuid,
    pub after: i64,
    pub through: Option<i64>,
}
