//! Additive opportunity counters. Divide only after combining all eligible samples.

use crate::{
    action::{Action, Outcome},
    schedule::slot::Slot,
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// Planned-day totals. A zero denominator has no percentage.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    pub done: u64,
    pub missed: u64,
    pub skipped: u64,
    pub paused: u64,
    pub upcoming: u64,
    pub late: u64,
    pub latency_ms: i64,
}

/// Every heatmap shade has a textual equivalent.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cell {
    Empty,
    Paused,
    Upcoming,
    Missed,
    Partial,
    Complete,
    Skipped,
}

impl Summary {
    /// Exactly one contribution per opportunity regardless of how many devices acted.
    pub fn record(&mut self, slot: Slot, winning: Option<Action>, now: Timestamp) {
        self.record_ref(&slot, winning.as_ref(), now);
    }

    /// Reduce a borrowed page or frozen action without copying its entire evidence.
    pub fn record_ref(&mut self, slot: &Slot, winning: Option<&Action>, now: Timestamp) {
        if slot.paused {
            self.paused += 1;
            return;
        }
        if slot.skipped
            || matches!(
                winning,
                Some(Action {
                    outcome: Outcome::Skip,
                    ..
                })
            )
        {
            self.skipped += 1;
            return;
        }
        if slot.when > now {
            self.upcoming += 1;
            return;
        }
        match winning {
            Some(Action {
                at,
                outcome: Outcome::Done { .. },
                ..
            }) => {
                self.done += 1;
                let delay = at.as_millisecond() - slot.when.as_millisecond();
                self.latency_ms = self.latency_ms.saturating_add(delay);
                self.late += u64::from(delay > 0);
            }
            _ => self.missed += 1,
        }
    }

    /// Goal counts share a denominator independent of the number of reminder times.
    pub fn goal(&mut self, amount: u64, target: u32, ended: bool) {
        let target = u64::from(target);
        let done = amount.min(target);
        self.done += done;
        if ended {
            self.missed += target - done;
        } else {
            self.upcoming += target - done;
        }
    }

    /// Return rounded percentage or no eligible slots.
    pub fn percent(self) -> Option<u64> {
        let n = u128::from(self.done) + u128::from(self.missed);
        // The numerator uses u128 so a u64 counter can never wrap before rounding.
        (u128::from(self.done) * 100 + n / 2)
            .checked_div(n)
            .map(|value| value as u64)
    }

    /// One semantic marker per cell, with all counts available in the accompanying table.
    pub fn cell(self) -> Cell {
        match (
            self.done,
            self.missed,
            self.upcoming,
            self.skipped,
            self.paused,
        ) {
            (0, 0, 0, 0, 0) => Cell::Empty,
            (0, 0, 0, 0, _) => Cell::Paused,
            (0, 0, 0, _, _) => Cell::Skipped,
            (0, 0, _, _, _) => Cell::Upcoming,
            (0, _, _, _, _) => Cell::Missed,
            (_, 0, 0, _, _) => Cell::Complete,
            _ => Cell::Partial,
        }
    }
}
/// Combine numerators and denominators before dividing.
impl std::ops::AddAssign for Summary {
    fn add_assign(&mut self, other: Self) {
        self.done += other.done;
        self.missed += other.missed;
        self.skipped += other.skipped;
        self.paused += other.paused;
        self.upcoming += other.upcoming;
        self.late += other.late;
        self.latency_ms = self.latency_ms.saturating_add(other.latency_ms);
    }
}
