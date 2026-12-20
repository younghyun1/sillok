//! Per-occurrence reduction shared by Today, the timeline and reporting.

use super::{range::Revision, report::Span};
use crate::error::SillokError as Error;
use jiff::{Timestamp, civil::Date};
use sillok_core::{
    action::{Action, Outcome},
    analytics::Summary,
    client::{Occasion, Ref},
    schedule::{
        calendar,
        expand::Window,
        rule::Cadence,
        slot::{Slot, SlotKey},
    },
};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

/// One named opportunity. Historical amounts keep the scale of the original revision.
pub(crate) struct Sample {
    pub at: Occasion,
    pub counts: Summary,
    pub amount: u64,
    pub goal_open: bool,
}

/// Limits are work budgets. The renderer never waits for an unbounded dense date range.
pub(crate) struct Visit<'a> {
    pub span: &'a Span,
    pub now: Timestamp,
    pub account: Uuid,
    pub budget: usize,
    pub preview: bool,
    pub refresh_ms: Option<i64>,
}

impl Visit<'_> {
    /// A wall-clock boundary can change a summary without a single database write.
    pub(super) fn boundary(&mut self, at: Timestamp) {
        if at > self.now {
            let ms = at.as_millisecond();
            self.refresh_ms = Some(match self.refresh_ms {
                Some(prior) => prior.min(ms),
                None => ms,
            });
        }
    }

    /// Return whether the visible range was complete.
    pub fn run(
        &mut self,
        key: Ref,
        revision: &Revision,
        mut emit: impl FnMut(Sample),
    ) -> Result<bool, Error> {
        let plan = &revision.plan;
        let from = self.span.from.max(plan.from);
        let until = self.span.until.min(revision.until);
        if until <= from {
            return Ok(true);
        }
        let member = match plan.assignment.member(self.account) {
            Ok(value) => value,
            Err(_) => None,
        };
        let goal = match plan.rule.cadence {
            Cadence::Goal { period, target, .. } => Some((period, target)),
            _ => None,
        };
        let zone = match plan.rule.validate() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut totals: BTreeMap<Date, u64> = BTreeMap::new();
        let mut seen = BTreeSet::new();
        if let Some((period, _)) = goal {
            if let Some((at, amount)) = revision.progress {
                totals.insert(zone.to_datetime(at).date(), amount);
            }
            for (op, amount) in revision.winners.values() {
                let date = match calendar::period_start(op.slot.wall.date(), period) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                *totals.entry(date).or_default() += amount;
            }
        }
        // Frozen actions are authoritative if an offset changed since the acting device resolved the time.
        for (op, amount) in revision.winners.values() {
            if op.slot.when < from || op.slot.when >= until || goal.is_some() {
                continue;
            }
            let at = occasion(key, revision, member, op.slot, Some(*op));
            let mut counts = Summary::default();
            self.boundary(at.slot.when);
            counts.record(at.slot, Some(*op), self.now);
            emit(Sample {
                at,
                counts,
                amount: *amount,
                goal_open: false,
            });
        }
        let mut slots = match plan.rule.expand(Window {
            from,
            until,
            anchor: revision.anchor,
        }) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        for _ in 0..512 {
            if self.budget == 0 {
                return Ok(false);
            }
            let page = match slots.page(self.budget.min(if self.preview { 16 } else { 512 })) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            self.budget = self.budget.saturating_sub(page.len().max(1));
            for slot in page {
                let winner = revision.winners.get(&slot.nominal);
                if winner.is_some() && goal.is_none() {
                    continue;
                }
                let (slot, op, amount) = match winner {
                    Some((op, total)) => (op.slot, Some(*op), *total),
                    None => (slot, None, 0),
                };
                if slot.when < from || slot.when >= until {
                    continue;
                }
                self.boundary(slot.when);
                let at = occasion(key, revision, member, slot, op);
                let mut counts = Summary::default();
                let mut goal_open = false;
                if let Some((period, target)) = goal
                    && slot.eligible()
                {
                    let start = match calendar::period_start(slot.wall.date(), period) {
                        Ok(value) => value,
                        Err(error) => return Err(error.into()),
                    };
                    let total = match totals.get(&start) {
                        Some(value) => *value,
                        None => 0,
                    };
                    if seen.insert(start) {
                        let (_, end) = match calendar::period_bounds(start, period, &zone) {
                            Ok(value) => value,
                            Err(error) => return Err(error.into()),
                        };
                        self.boundary(end);
                        counts.goal(total, target, end <= self.now);
                    }
                    goal_open =
                        total < u64::from(target) && !matches!(at.outcome, Some(Outcome::Skip));
                } else {
                    counts.record(slot, op, self.now);
                }
                emit(Sample {
                    at,
                    counts,
                    amount,
                    goal_open,
                });
                if self.preview && slot.eligible() && at.open() {
                    return Ok(true);
                }
            }
            if slots.finished() {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// The member identifier is derived from assignment, independent of the GUI state.
fn occasion(
    key: Ref,
    revision: &Revision,
    member: Option<Uuid>,
    slot: Slot,
    action: Option<Action>,
) -> Occasion {
    let id = SlotKey {
        archive: key.archive,
        series: key.item,
        revision: revision.id,
        nominal: slot.nominal,
        member,
    };
    Occasion {
        amount: match &revision.plan.measure {
            Some(measure) => measure.amount,
            None => 1,
        },
        key: id,
        slot,
        outcome: action.map(|a| a.outcome),
        actor: action.map(|a| a.actor),
        action: action.map(|a| a.id),
        actual: action.map(|a| a.at),
        eligible: revision.allowed,
    }
}
