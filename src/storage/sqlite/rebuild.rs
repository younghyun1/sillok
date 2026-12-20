//! Projection rebuilds and bulk event merges.
//!
//! The event table is never rewritten wholesale, so a rebuild only deletes
//! and replays projection rows inside one transaction. There is no file swap
//! and no backup to accumulate.

use rusqlite::Connection;
#[cfg(not(target_arch = "wasm32"))]
use rusqlite::TransactionBehavior;

#[cfg(not(target_arch = "wasm32"))]
use crate::domain::event::envelope::Event;
use crate::error::SillokError;
#[cfg(not(target_arch = "wasm32"))]
use crate::storage::sqlite::events;
#[cfg(not(target_arch = "wasm32"))]
use crate::storage::sqlite::open::Store;
use crate::storage::sqlite::records;

/// What a rebuild derived.
#[derive(Debug, Clone, Default)]
pub struct RebuildSummary {
    pub events: usize,
    pub records: usize,
    pub unknown_events: usize,
    pub warnings: Vec<String>,
}

impl RebuildSummary {
    /// Warnings can be numerous for a damaged log. Bound output and allocations.
    pub(super) fn warn(&mut self, make: impl FnOnce() -> String) {
        if self.warnings.len() < 20 {
            self.warnings.push(make());
        } else if self.warnings.len() == 20 {
            self.warnings
                .push("Additional replay warnings omitted".into());
        }
    }
}

/// What a merge changed.
#[derive(Debug, Clone, Default)]
pub struct MergeSummary {
    pub added: usize,
    pub replaced: usize,
    pub rebuild: Option<RebuildSummary>,
}

/// Replaces every projection row with a replay of the event table.
pub fn rebuild(conn: &Connection) -> Result<RebuildSummary, SillokError> {
    if conn.is_autocommit() {
        return Err(SillokError::operation(
            "repair_transaction",
            "repair requires a write transaction",
        ));
    }
    // Tag rows cascade. Parent FKs are deferred until all records have been restored.
    match conn.execute("DELETE FROM record", []) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    super::audit::replay::project(conn, |record| records::upsert(conn, &record))
}

#[cfg(not(target_arch = "wasm32"))]
impl Store<'_> {
    /// Rebuilds the projection in one transaction.
    pub fn rebuild_projection(&mut self) -> Result<RebuildSummary, SillokError> {
        let tx = match self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let summary = match rebuild(&tx) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match tx.commit() {
            Ok(()) => Ok(summary),
            Err(error) => Err(error.into()),
        }
    }

    /// Inserts new events, overwrites `replacements` (same id, winning bytes),
    /// and rebuilds the projection when anything changed.
    pub fn merge(
        &mut self,
        additions: &[Event],
        replacements: &[Event],
    ) -> Result<MergeSummary, SillokError> {
        let tx = match self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut summary = MergeSummary::default();
        for event in additions {
            match events::insert(&tx, event) {
                Ok(true) => summary.added += 1,
                Ok(false) => {}
                Err(error) => return Err(error),
            }
        }
        for event in replacements {
            if let Err(error) = events::replace(&tx, event) {
                return Err(error);
            }
            summary.replaced += 1;
        }
        if summary.added > 0 || summary.replaced > 0 {
            match rebuild(&tx) {
                Ok(value) => summary.rebuild = Some(value),
                Err(error) => return Err(error),
            }
        }
        match tx.commit() {
            Ok(()) => Ok(summary),
            Err(error) => Err(error.into()),
        }
    }
}
