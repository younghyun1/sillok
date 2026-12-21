//! Per-occurrence reduction shared by Today, the timeline and reporting.

use super::{range::Revision, report::Span};
use crate::error::SillokError as Error;
use jiff::{Timestamp, civil::Date};
use sillok_core::{
    action::{Action, Outcome},
    analytics::Summary,
    chores::Mark,
    client::{Occasion, Ref},
    schedule::{
        calendar,
        expand::Window,
        rule::{Cadence, Period},
        slot::{Slot, SlotKey},
    },
};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

/// Identity is shared by every slot of a schedule revision.
struct Series<'a> {
    key: Ref,
    revision: &'a Revision,
    member: Option<Uuid>,
}

/// Reports need the resolved slot and counts. Only the agenda builds full action tokens.
pub(super) struct Sample<'a> {
    series: &'a Series<'a>,
    pub slot: &'a Slot,
    pub action: Option<&'a Action>,
    pub counts: Summary,
    pub amount: u64,
    goal: Option<GoalProgress>,
}

/// A weekly quota has one deadline. Its check-ins can be on several different days.
struct GoalProgress {
    total: u64,
    target: u32,
    deadline: bool,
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
    pub(super) fn run(
        &mut self,
        key: Ref,
        revision: &Revision,
        mut emit: impl FnMut(Sample<'_>),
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
        let series = Series {
            key,
            revision,
            member,
        };
        let goal = match plan.rule.cadence {
            Cadence::Goal { period, target, .. } => Some((period, target)),
            _ => None,
        };
        let mut slots = match plan.rule.expand(Window {
            from,
            until,
            anchor: revision.anchor,
        }) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut totals: BTreeMap<Date, u64> = BTreeMap::new();
        let mut seen = BTreeSet::new();
        if let Some((period, _)) = goal {
            if let Some((at, amount)) = revision.progress {
                totals.insert(slots.zone().to_datetime(at).date(), amount);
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
            let mut counts = Summary::default();
            self.boundary(op.slot.when);
            counts.record_ref(&op.slot, Some(op), self.now);
            emit(Sample {
                series: &series,
                slot: &op.slot,
                action: Some(op),
                counts,
                amount: *amount,
                goal: None,
            });
        }
        for _ in 0..512 {
            if self.budget == 0 {
                return Ok(false);
            }
            let page = match slots.page(self.budget.min(if self.preview { 16 } else { 512 })) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            self.budget = self.budget.saturating_sub(page.len().max(1));
            for slot in &page {
                let winner = revision.winners.get(&slot.nominal);
                if winner.is_some() && goal.is_none() {
                    continue;
                }
                let (slot, op, amount) = match winner {
                    Some((op, total)) => (&op.slot, Some(op), *total),
                    None => (slot, None, 0),
                };
                if slot.when < from || slot.when >= until {
                    continue;
                }
                self.boundary(slot.when);
                let mut counts = Summary::default();
                let mut progress = None;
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
                        let (_, end) = match calendar::period_bounds(start, period, slots.zone()) {
                            Ok(value) => value,
                            Err(error) => return Err(error.into()),
                        };
                        self.boundary(end);
                        counts.goal(total, target, end <= self.now);
                    }
                    progress = Some(GoalProgress {
                        total,
                        target,
                        deadline: period == Period::Day
                            || calendar::days(start, slot.wall.date()) == 6,
                    });
                } else {
                    counts.record_ref(slot, op, self.now);
                }
                let sample = Sample {
                    series: &series,
                    slot,
                    action: op,
                    counts,
                    amount,
                    goal: progress,
                };
                let stop = self.preview && sample.occasion().open();
                emit(sample);
                if stop {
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

impl Sample<'_> {
    pub(super) fn goal_open(&self) -> bool {
        self.goal
            .as_ref()
            .is_some_and(|g| g.total < u64::from(g.target))
            && !self
                .action
                .is_some_and(|op| matches!(op.outcome, Outcome::Skip))
    }

    /// Aggregate goal counts are charged once per period, on the first visible
    /// reminder. The graph instead records each actual slot and at most one gap
    /// on the deadline day. A clipped week must not invent a Monday check-in.
    pub(super) fn mark(&self, mark: &mut Mark, date: Date, today: Date, now: Timestamp) {
        let Some(goal) = &self.goal else {
            let early = self.counts.upcoming > 0
                && self
                    .action
                    .is_some_and(|a| matches!(a.outcome, Outcome::Done { .. }));
            mark.record(self.counts, date < today, early);
            return;
        };
        let mut counts = Summary::default();
        if self.amount > 0 {
            counts.done = 1;
            counts.upcoming = u64::from(goal.total < u64::from(goal.target));
        } else if self
            .action
            .is_some_and(|a| matches!(a.outcome, Outcome::Skip))
        {
            counts.skipped = 1;
        } else if goal.total == 0 && (goal.deadline || date >= today) {
            if self.slot.when <= now {
                counts.missed = 1;
            } else {
                counts.upcoming = 1;
            }
        }
        mark.record(counts, date < today, false);
    }

    /// Only owned display rows and action tokens can outlive the page or winning record.
    pub(super) fn occasion(&self) -> Occasion {
        let revision = self.series.revision;
        Occasion {
            amount: match &revision.plan.measure {
                Some(measure) => measure.amount,
                None => 1,
            },
            key: SlotKey {
                archive: self.series.key.archive,
                series: self.series.key.item,
                revision: revision.id,
                nominal: self.slot.nominal,
                member: self.series.member,
            },
            slot: *self.slot,
            outcome: self.action.map(|a| a.outcome),
            actor: self.action.map(|a| a.actor),
            action: self.action.map(|a| a.id),
            actual: self.action.map(|a| a.at),
            eligible: revision.allowed,
        }
    }
}
