//! Authenticated current-state checkpoint. The relay stores only bounded ciphertext pages.

use crate::{
    Error, OBJECT_LIMIT, Result, VERSION,
    box_key::{Ciphertext, Key},
};
use serde::{Deserialize, Serialize};
use sillok_core::{
    policy::Scope,
    schedule::slot::Anchor,
    task::{Change, Event},
};
use uuid::Uuid;
use zeroize::Zeroizing;

pub const MAX_BYTES: usize = 11 * 1024 * 1024;
pub const MAX_RECORDS: usize = 32768;

/// Only enough information to resume a shared completion-relative cadence is included.
#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Pivot {
    pub revision: Uuid,
    pub anchor: Anchor,
}

/// Only the total towards a currently active collective goal, without check-in times or authors.
#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Progress {
    pub revision: Uuid,
    pub start: jiff::Timestamp,
    pub amount: u64,
}

/// Current values use their existing version IDs for future edits. No prior bodies are retained.
#[derive(Serialize, Deserialize, Default, Debug)]
#[serde(deny_unknown_fields)]
pub struct Baseline {
    pub values: Vec<Event>,
    pub pivots: Vec<Pivot>,
    pub progress: Vec<Progress>,
}

/// A signed digest commits to all ciphertexts, their order, and the fresh epoch.
#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pages: Vec<Ciphertext>,
}

impl Baseline {
    /// Reject attempts to smuggle past actions, legacy records or destructive operations through a snapshot.
    pub fn validate(&self, scope: Scope, issuer: Uuid) -> Result<()> {
        if self.progress.len() > self.values.len()
            || self.values.len() > MAX_RECORDS
            || self.pivots.len() > self.values.len()
        {
            return Err(Error::Limit);
        }
        let mut goals = std::collections::BTreeMap::new();
        let mut revisions = std::collections::BTreeSet::new();
        let mut identities = std::collections::BTreeSet::new();
        for value in &self.values {
            if value.author != issuer
                || value.archive != scope.archive
                || !identities.insert(value.id)
            {
                return Err(Error::Scope);
            }
            match &value.change {
                Change::Save { base: None, .. }
                | Change::Group { base: None, .. }
                | Change::Filter { base: None, .. } => {}
                Change::Remind {
                    base: None, seen, ..
                } if seen.is_empty() => {}
                Change::Schedule {
                    base: None, plan, ..
                } => {
                    if let Some(plan) = plan
                        && let sillok_core::schedule::rule::Cadence::Goal { period, .. } =
                            plan.rule.cadence
                        && plan.assignment != sillok_core::policy::Assignment::Each
                    {
                        let zone = match plan.rule.validate() {
                            Ok(value) => value,
                            Err(error) => return Err(error.into()),
                        };
                        let (first, _) = match sillok_core::schedule::calendar::period_bounds(
                            zone.to_datetime(value.recorded).date(),
                            period,
                            &zone,
                        ) {
                            Ok(value) => value,
                            Err(error) => return Err(error.into()),
                        };
                        goals.insert(value.id, first);
                    }
                    if plan.as_ref().is_some_and(|v| {
                        matches!(
                            v.rule.cadence,
                            sillok_core::schedule::rule::Cadence::After { .. }
                        )
                    }) {
                        revisions.insert(value.id);
                    }
                }
                _ => return Err(Error::Scope),
            }
        }
        for progress in &self.progress {
            if goals.remove(&progress.revision) != Some(progress.start)
                || !(1..=1_000_000_000_000).contains(&progress.amount)
            {
                return Err(Error::Scope);
            }
        }
        for pivot in &self.pivots {
            if !revisions.remove(&pivot.revision)
                || pivot.anchor.action.is_nil()
                || pivot.anchor.closed == 0
            {
                return Err(Error::Scope);
            }
        }
        Ok(())
    }

    /// Segment only after enforcing the plaintext budget. Per-object limits also apply to each chunk.
    pub fn seal(&self, scope: Scope, issuer: Uuid, key: &Key) -> Result<Snapshot> {
        match self.validate(scope, issuer) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let body = match serde_json::to_vec(self) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let body = Zeroizing::new(body);
        if body.len() > MAX_BYTES {
            return Err(Error::Limit);
        }
        let chunks = body.chunks(OBJECT_LIMIT);
        let n = chunks.len();
        let mut pages = Vec::with_capacity(n);
        for (i, chunk) in chunks.enumerate() {
            let context =
                match serde_json::to_vec(&("sillok-baseline", VERSION, scope, issuer, n, i)) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
            let sealed = match key.seal(&context, chunk) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            pages.push(sealed);
        }
        Ok(Snapshot { pages })
    }
}

impl Snapshot {
    /// Every page is authenticated before the first record is materialized.
    pub fn open(&self, scope: Scope, issuer: Uuid, key: &Key) -> Result<Baseline> {
        let n = self.pages.len();
        if n == 0 || n > MAX_BYTES.div_ceil(OBJECT_LIMIT) {
            return Err(Error::Limit);
        }
        let mut bytes = Zeroizing::new(Vec::new());
        for (i, page) in self.pages.iter().enumerate() {
            let context =
                match serde_json::to_vec(&("sillok-baseline", VERSION, scope, issuer, n, i)) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
            let chunk = match key.open(&context, page) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if bytes.len() + chunk.len() > MAX_BYTES || (i + 1 < n && chunk.len() != OBJECT_LIMIT) {
                return Err(Error::Limit);
            }
            bytes.extend_from_slice(&chunk);
        }
        let data: Baseline = match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        drop(bytes);
        match data.validate(scope, issuer) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(data)
    }
}
