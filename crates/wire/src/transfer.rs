//! Authenticated upload groups and bounded, independently verifiable download slices.

use crate::{
    Error, OBJECT_LIMIT, PAGE_COUNT, PAGE_LIMIT, Result,
    checkpoint::Checkpoint,
    device::{Device, Identity},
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
    /// Sign one group and check its JSON size without re-encoding the objects.
    /// The empty changes array already supplies both brackets, leaving only
    /// the canonical object bytes and one comma between adjacent entries.
    pub fn signed(device: &Device, scope: Scope, batch: Batch) -> Result<Self> {
        let Batch {
            generation,
            changes,
        } = batch;
        let (checkpoint, objects) = match Checkpoint::measure(device, scope, &changes) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut upload = Self {
            batch: Batch {
                generation,
                changes: Vec::new(),
            },
            checkpoint,
        };
        let size = match upload.with_objects(objects, changes.len()) {
            Ok(size) => size,
            Err(error) => return Err(error),
        };
        upload.batch.changes = changes;
        match upload.batch.validate(size, size > PAGE_LIMIT) {
            Ok(()) => Ok(upload),
            Err(error) => Err(error),
        }
    }

    /// Sum the empty batch framing and the object bytes already hashed.
    pub(crate) fn with_objects(&self, objects: usize, count: usize) -> Result<usize> {
        let base = match crate::json_size::count(self) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(base
            .saturating_add(objects)
            .saturating_add(count.saturating_sub(1)))
    }

    /// Verify both signatures, every ciphertext digest and the claimed operation class before storage.
    pub fn verify(
        &self,
        identity: &Identity,
        scope: Scope,
        role: Role,
        size: usize,
        large: bool,
    ) -> Result<()> {
        self.verify_with(identity, scope, role, size, large, |change| {
            self.checkpoint.covers(change)
        })
    }

    /// Only release canonical storage records after the entire group verifies.
    pub fn verified_records(
        &self,
        identity: &Identity,
        scope: Scope,
        role: Role,
        size: usize,
        large: bool,
    ) -> Result<Vec<Vec<u8>>> {
        let mut records = Vec::with_capacity(self.batch.changes.len().min(PAGE_COUNT));
        match self.verify_with(identity, scope, role, size, large, |change| {
            match self.checkpoint.covered_bytes(change) {
                Ok(data) => {
                    records.push(data);
                    Ok(())
                }
                Err(error) => Err(error),
            }
        }) {
            Ok(()) => Ok(records),
            Err(error) => Err(error),
        }
    }

    /// Validate all metadata and signatures before trusting a batch on either route.
    fn verify_with(
        &self,
        identity: &Identity,
        scope: Scope,
        role: Role,
        size: usize,
        large: bool,
        mut coverage: impl FnMut(&Envelope) -> Result<()>,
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
            match coverage(change) {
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
    #[serde(deserialize_with = "page_items")]
    pub entries: Vec<Delivered>,
    #[serde(deserialize_with = "page_items")]
    pub proofs: Vec<Checkpoint>,
}

/// Both JSON arrays and binary lengths are untrusted. Reject counts before
/// reserving storage, and bound readers that cannot report a count.
pub(crate) fn page_items<'de, T, D>(reader: D) -> std::result::Result<Vec<T>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    use serde::de::{Error as _, SeqAccess, Visitor};
    use std::{fmt, marker::PhantomData};
    struct Items<T>(PhantomData<T>);
    impl<'de, T: Deserialize<'de>> Visitor<'de> for Items<T> {
        type Value = Vec<T>;

        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("a bounded array of transfer items")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Vec<T>, A::Error> {
            let mut items = match seq.size_hint() {
                Some(n) if n > PAGE_COUNT => {
                    return Err(A::Error::custom("too many transfer items"));
                }
                Some(n) => Vec::with_capacity(n),
                None => Vec::new(),
            };
            loop {
                match seq.next_element() {
                    Ok(None) => return Ok(items),
                    Ok(Some(item)) if items.len() < PAGE_COUNT => items.push(item),
                    Ok(Some(_)) => return Err(A::Error::custom("too many transfer items")),
                    Err(error) => return Err(error),
                }
            }
        }
    }
    reader.deserialize_seq(Items(PhantomData))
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
