//! Deterministic replay of corrections and competing check-ins for one scoped slot.

use crate::{
    Error, Result,
    client::Occasion,
    policy::{Assignment, Class, Role},
    schedule::slot::{Anchor, Slot, SlotKey},
};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

/// Measured values are exact scaled integers. The unit and scale belong to the revision.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type", deny_unknown_fields)]
pub enum Outcome {
    Done { amount: u32 },
    Skip,
    Snooze { until: Timestamp },
    Undo,
}

/// Older local replies carry no quantity for an individual planned time.
pub(crate) const fn default_amount() -> u32 {
    1
}

impl Occasion {
    /// One check-in must not close another nominal time.
    pub fn open(&self) -> bool {
        self.eligible
            && self.slot.eligible()
            && !matches!(self.outcome, Some(Outcome::Done { .. } | Outcome::Skip))
    }

    /// A correction targets one live operation. The vault rechecks authority at commit time.
    pub fn can_undo(&self, account: Uuid, editable: bool) -> bool {
        self.eligible
            && self.slot.eligible()
            && self.action.is_some()
            && self
                .actor
                .is_some_and(|author| editable || author == account)
            && matches!(
                self.outcome,
                Some(Outcome::Done { .. } | Outcome::Skip | Outcome::Snooze { .. })
            )
    }

    /// A snooze changes the list time. The timeline, adherence and action token keep the original slot.
    pub fn list_time(&self) -> Timestamp {
        match self.outcome {
            Some(Outcome::Snooze { until }) => until,
            _ => self.slot.when,
        }
    }
}

/// One immutable operation, including frozen time resolution from the acting device.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub id: Uuid,
    pub key: SlotKey,
    pub slot: Slot,
    pub actor: Uuid,
    pub at: Timestamp,
    pub outcome: Outcome,
    pub supersedes: Option<Uuid>,
}

impl Action {
    /// Validate against the referenced membership and schedule before admitting a change.
    pub fn authorize(
        &self,
        role: Role,
        assignment: Assignment,
        expected: &Slot,
        previous: Option<&Action>,
    ) -> Result<()> {
        let member = match assignment.member(self.actor) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if !role.allows(Class::Outcome)
            || member != self.key.member
            || self.slot != *expected
            || !expected.eligible()
            || self.key.nominal != expected.nominal
        {
            return Err(Error::Denied);
        }
        if self.id.is_nil() || self.actor.is_nil() || self.supersedes == Some(self.id) {
            return Err(Error::Invalid("action identity"));
        }
        if let Some(target) = previous {
            if target.key != self.key
                || self.supersedes != Some(target.id)
                || matches!(target.outcome, Outcome::Undo)
                || (role < Role::Editor && target.actor != self.actor)
            {
                return Err(Error::Denied);
            }
        } else if self.supersedes.is_some() {
            return Err(Error::Reference);
        }
        match self.outcome {
            Outcome::Done {
                amount: 0 | 1_000_001..,
            } => Err(Error::Invalid("amount")),
            Outcome::Snooze { until } if until <= self.at || until <= self.slot.when => {
                Err(Error::Invalid("snooze"))
            }
            Outcome::Undo if previous.is_none() => Err(Error::Reference),
            Outcome::Done { .. } | Outcome::Skip | Outcome::Snooze { .. } | Outcome::Undo => Ok(()),
        }
    }

    /// Compute the next anchor only for a winning terminal operation.
    pub fn anchor(self, closed: u32) -> Option<Anchor> {
        let at = match self.outcome {
            Outcome::Done { .. } => self.at,
            Outcome::Skip => self.slot.when,
            Outcome::Snooze { .. } | Outcome::Undo => return None,
        };
        Some(Anchor {
            action: self.id,
            at,
            closed,
        })
    }

    /// A terminal completion dominates Skip. Newest snooze wins only within its member scope.
    fn rank(&self) -> (u8, Uuid) {
        let order = match self.outcome {
            Outcome::Done { .. } => 3,
            Outcome::Skip => 2,
            Outcome::Snooze { .. } => 1,
            Outcome::Undo => 0,
        };
        (order, self.id)
    }
}

/// The maximum number of corrections resolved for a single opportunity.
pub const MAX_ACTIONS: usize = 1024;

/// Aggregate distinct live check-ins for flexible goals. A conflicting edit of one amount counts once.
#[derive(Debug, Copy, Clone, Default, PartialEq, Eq)]
pub struct ResultSet {
    pub winner: Option<Action>,
    pub total: u64,
    pub checks: u32,
}

/// Reconstruct one opportunity in arbitrary arrival order. Duplicates with unequal bytes are rejected.
pub fn replay(actions: &[Action], member: Uuid) -> Result<ResultSet> {
    if actions.len() > MAX_ACTIONS {
        return Err(Error::Limit);
    }
    let mut known = BTreeMap::new();
    let mut hidden = BTreeSet::new();
    let mut edits = BTreeMap::new();
    for op in actions {
        if actions.first().is_some_and(|first| first.key != op.key) {
            return Err(Error::Reference);
        }
        if let Some(old) = known.insert(op.id, op)
            && old != op
        {
            return Err(Error::Collision);
        }
        if let Some(target) = op.supersedes {
            hidden.insert(target);
        }
    }
    for op in known.values().copied() {
        let mut root = op;
        let mut depth = 0;
        while let Some(target) = root.supersedes {
            depth += 1;
            if depth > 32 {
                return Err(Error::Invalid("correction chain"));
            }
            root = match known.get(&target) {
                Some(value) if !matches!(value.outcome, Outcome::Undo) => value,
                _ => return Err(Error::Reference),
            };
        }
        if hidden.contains(&op.id)
            || matches!(op.outcome, Outcome::Undo)
            || (matches!(op.outcome, Outcome::Snooze { .. }) && op.actor != member)
        {
            continue;
        }
        let best = edits.entry(root.id).or_insert(op);
        if op.rank() > best.rank() {
            *best = op;
        }
    }
    let mut result = ResultSet::default();
    for op in edits.into_values() {
        if let Outcome::Done { amount } = op.outcome {
            result.checks += 1;
            result.total += u64::from(amount);
        }
        if result.winner.is_none_or(|old| op.rank() > old.rank()) {
            result.winner = Some(*op);
        }
    }
    Ok(result)
}

/// Bound the default snooze by the following opportunity.
pub fn snooze(now: Timestamp, minutes: u16, next: Option<Timestamp>) -> Result<Timestamp> {
    if minutes == 0 {
        return Err(Error::Invalid("snooze length"));
    }
    let proposed = match now.checked_add(SignedDuration::from_mins(i64::from(minutes))) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match next {
        Some(limit) if limit <= now => Err(Error::Conflict),
        Some(limit) => Ok(proposed.min(limit)),
        None => Ok(proposed),
    }
}

/// Concurrent disables dominate. A later enable has to observe the current disable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Switch {
    pub id: Uuid,
    pub observed: Option<Uuid>,
    pub enabled: bool,
}

impl Switch {
    /// Only competing direct successors of the same base can be resolved without further history.
    pub fn successor(self, other: Self) -> Result<Self> {
        if other.observed == Some(self.id) {
            return Ok(other);
        }
        if self.observed == Some(other.id) {
            return Ok(self);
        }
        if self.observed != other.observed {
            return Err(Error::Reference);
        }
        if (!other.enabled, other.id) > (!self.enabled, self.id) {
            Ok(other)
        } else {
            Ok(self)
        }
    }
}
