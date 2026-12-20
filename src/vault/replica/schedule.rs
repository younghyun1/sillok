//! Select work once per authenticated directory. No network wait holds the SQLCipher writer.
use super::keys::Pinned;
use crate::{
    error::SillokError as Error,
    vault::{column, profile::Vault},
};
use jiff::Timestamp;
use rusqlite::Row;
use sillok_core::policy::Scope;
use sillok_wire::{
    directory::{Head, validate},
    protocol::Cursor,
};
use std::collections::BTreeMap;
use uuid::Uuid;

/// Only matching, accepted bindings can transfer independently. A receipt
/// invalidation still wakes a current binding even if no content changed.
pub enum Work {
    Inspect,
    Transfer(Pinned),
    Current(Pinned),
}

/// A snapshot for scheduling only. Commits must still recheck the durable pin.
pub struct Step {
    pub head: Head,
    pub work: Work,
}

/// Check both queues by their indexed prefixes. A Git-forwarded operation
/// precedes local work and is absent from the service outbox.
const BINDINGS: &str = "SELECT archive_id,archive_stream_id,archive_epoch,archive_checkpoint,
    destination_generation,destination_position,member_role,
    EXISTS(SELECT 1 FROM outbox WHERE outbox_archive_id=archive_id AND outbox_kind='service')
    OR EXISTS(SELECT 1 FROM forwarding WHERE forwarding_archive_id=archive_id AND forwarding_epoch=archive_epoch)
    FROM destination JOIN archive ON archive_id=destination_archive_id
    JOIN member ON member_archive_id=archive_id AND member_epoch=archive_epoch AND member_account_id=?1
    WHERE destination_kind='service' AND destination_failure IS NULL
    AND destination_generation IS NOT NULL AND archive_checkpoint IS NOT NULL
    AND NOT EXISTS(SELECT 1 FROM withdrawn WHERE withdrawn_archive_id=archive_id)
    LIMIT 257";

impl Vault {
    /// A failed or ambiguous inventory must never drive withdrawal. Preserve
    /// server order across membership changes and newly discovered cohorts.
    pub fn sync_plan(&mut self, heads: &[Head], now: Timestamp) -> Result<Vec<Step>, Error> {
        match validate(heads) {
            Ok(()) => {}
            Err(error) => return Err(error.into()),
        }
        let streams: Vec<_> = heads.iter().map(|h| h.scope.stream).collect();
        let held = match self.reconcile(&streams, now) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut plan = Vec::with_capacity(heads.len());
        let mut indexes = BTreeMap::new();
        for &head in heads {
            if held.contains(&head.scope.archive) {
                continue;
            }
            if head.accepted && !head.blocked {
                indexes.insert(head.scope.archive, plan.len());
            }
            plan.push(Step {
                head,
                work: Work::Inspect,
            });
        }
        if indexes.is_empty() {
            return Ok(plan);
        }
        let mut stmt = match self.conn.prepare_cached(BINDINGS) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut rows = match stmt.query([self.account]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        loop {
            let row = match rows.next() {
                Ok(Some(value)) => value,
                Ok(None) => break,
                Err(error) => return Err(error.into()),
            };
            let id: Uuid = match row.get(0) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let Some(&index) = indexes.get(&id) else {
                continue;
            };
            let step = &mut plan[index];
            step.work = match classify(row, &step.head) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
        }
        Ok(plan)
    }
}

/// A changed pin, role, stream or generation always takes the full reconciliation path.
fn classify(row: &Row<'_>, head: &Head) -> Result<Work, Error> {
    let (archive, stream, epoch, pin, generation, position) =
        match <(Uuid, Uuid, i64, [u8; 32], Uuid, i64)>::try_from(row) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
    let role = match column::role(row, 6) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let queued: bool = match row.get(7) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let scope = Scope {
        archive,
        stream,
        epoch,
    };
    if head.scope != scope
        || head.pin != pin
        || head.role != role
        || head.cursor.generation != generation
        || !(head.after..=head.cursor.position).contains(&position)
    {
        return Ok(Work::Inspect);
    }
    let binding = Pinned {
        scope,
        role,
        pin,
        cursor: Cursor {
            generation,
            position,
        },
    };
    if queued || position != head.cursor.position || position != head.acknowledged {
        Ok(Work::Transfer(binding))
    } else {
        Ok(Work::Current(binding))
    }
}
