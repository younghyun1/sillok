//! Validate completed schedule fields through the shared rule engine before saving.

use super::schedule::{Preset, RuleField as F, Schedule};
use jiff::{
    Timestamp,
    civil::{Date, Time},
};
use sillok_core::{
    policy::Assignment,
    schedule::rule::{Cadence, Hours, Pause, Rule},
    task::{Label, Measure, Plan, Reminder},
};
use std::str::FromStr;
use uuid::Uuid;

pub(super) type Form<T> = Result<T, &'static str>;

/// Incomplete controls stay editable. Parsing never creates a default on invalid input.
pub fn parse<T: FromStr>(raw: &str, label: &'static str) -> Form<T> {
    match raw.trim().parse() {
        Ok(value) => Ok(value),
        Err(_) => Err(label),
    }
}

/// An empty field is distinct from a malformed one.
pub fn optional<T: FromStr>(raw: &str, label: &'static str) -> Form<Option<T>> {
    if raw.trim().is_empty() {
        return Ok(None);
    }
    let value = match parse(raw, label) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(Some(value))
}

impl Schedule {
    /// Tap-to-save and preview take the same validation path.
    pub fn plan(
        &self,
        original: Option<&Plan>,
        now: Timestamp,
        device: Uuid,
        shared: bool,
    ) -> Form<Plan> {
        let date: Date = match parse(self.get(F::Start), "Use a valid start date in YYYY-MM-DD.") {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut times = Vec::new();
        if !self.get(F::Times).trim().is_empty() {
            for raw in self.get(F::Times).split(',') {
                if times.len() == 96 {
                    return Err("Use at most 96 times per day.");
                }
                let time: Time = match parse(raw, "Enter times as HH:MM separated by commas.") {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                times.push(time);
            }
        }
        times.sort_unstable();
        if times.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err("Two reminders use the same time. Choose a different time or remove one.");
        }
        let first = match times.first() {
            Some(value) => *value,
            None if matches!(self.preset, Preset::DailyGoal | Preset::WeeklyGoal) => Time::MIN,
            None => return Err("Enter at least one time."),
        };
        let cadence = match self.cadence(times) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut rule = Rule::new(
            date.to_datetime(first),
            self.get(F::Zone).trim().into(),
            cadence,
        );
        let through = match optional(self.get(F::Through), "Use a valid final date.") {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let count = match optional(self.get(F::Count), "Use a positive occurrence limit.") {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        rule.through = through;
        rule.count = count;
        if let Some(old) = original {
            if !self.clear_pauses {
                rule.pauses.extend_from_slice(&old.rule.pauses);
            }
            if rule.cadence == old.rule.cadence && rule.start == old.rule.start {
                if rule.zone == old.rule.zone {
                    rule.resume = old.rule.resume;
                }
                rule.exceptions.extend_from_slice(&old.rule.exceptions);
            }
        }
        if !self.get(F::PauseFrom).is_empty() || !self.get(F::PauseUntil).is_empty() {
            let from = match parse(self.get(F::PauseFrom), "Enter the first day to pause.") {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let through = match parse(self.get(F::PauseUntil), "Enter the final day to pause.") {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            rule.pauses.push(Pause { from, through });
        }
        let assignment = match self.get(F::Assignee).trim() {
            "anyone" => Assignment::Anyone,
            "each" => Assignment::Each,
            raw => {
                let id = match parse(raw, "Choose anyone, each or a member ID.") {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Assignment::Member(id)
            }
        };
        let measure = if self.get(F::Unit).trim().is_empty() {
            None
        } else {
            let unit = match Label::try_new(self.get(F::Unit)) {
                Ok(value) => value,
                Err(_) => return Err("Choose a shorter unit."),
            };
            let scale = match parse(self.get(F::Scale), "Enter the unit scale from 0 to 6.") {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let amount = match parse(
                self.get(F::Amount),
                "Enter the number of scaled units per check-in.",
            ) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            Some(Measure {
                unit,
                amount,
                scale,
            })
        };
        let follow_device = if self.follow
            && !matches!(
                rule.cadence,
                Cadence::After { .. } | Cadence::Interval { .. }
            ) {
            match original.and_then(|p| p.follow_device) {
                Some(id) => Some(id),
                None => Some(device),
            }
        } else {
            None
        };
        let plan = Plan {
            rule,
            assignment,
            measure,
            from: now,
            follow_device,
        };
        if plan.validate(shared).is_err() {
            return Err(
                "Check the zone, times, interval and end date. Shared schedules need a fixed zone.",
            );
        }
        Ok(plan)
    }

    /// Reminder changes never create new slot IDs.
    pub fn reminder(&self) -> Form<Reminder> {
        let quiet = if self.quiet {
            let start = match parse(self.get(F::QuietFrom), "Enter the first quiet hour.") {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let end = match parse(self.get(F::QuietUntil), "Enter the end of quiet hours.") {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if start == end {
                return Err("Quiet hours must have separate start and end times.");
            }
            Some(Hours { start, end })
        } else {
            None
        };
        Ok(Reminder {
            enabled: self.enabled,
            strong: self.strong,
            sensitive: self.sensitive,
            quiet,
            defer: self.defer,
        })
    }
}
