//! One forecast for all front ends. Keep seven daily summaries and three
//! examples per day. Never retain the expanded stream in the editor.
use crate::edit::{Creation, Editor};
use jiff::{SignedDuration, Timestamp, civil::Date, tz::TimeZone};
use sillok_core::{
    schedule::{
        clock::{quiet, resolve},
        description,
        expand::{PAGE, Window},
        rule::{Cadence, Rule},
        slot::Slot,
    },
    task::Reminder,
};
use std::collections::BTreeSet;
use uuid::Uuid;

/// Compact, transient values, excluded from saved drafts.
#[derive(Default)]
pub struct Week {
    pub days: Vec<Day>,
    pub selected: Option<usize>,
    pub note: Option<String>,
    pub cadence: String,
}

pub struct Day {
    pub date: Date,
    pub slots: u16,
    pub alerts: u16,
    pub samples: Vec<String>,
    pub quiet: u16,
    pub skipped: u16,
    pub adjusted: u16,
    pub grouped: u16,
}

impl Day {
    /// Store counts even for quiet days. Only a few sample times need strings.
    fn new(date: Date) -> Self {
        Self {
            date,
            slots: 0,
            alerts: 0,
            samples: Vec::new(),
            quiet: 0,
            skipped: 0,
            adjusted: 0,
            grouped: 0,
        }
    }

    /// The local date can change across a clock gap or a rescheduled exception.
    fn add(
        &mut self,
        slot: Slot,
        zone: &TimeZone,
        alarm: Option<Timestamp>,
        grouped: bool,
        enabled: bool,
    ) {
        let quiet = enabled && slot.eligible() && alarm != Some(slot.when);
        self.slots += 1;
        self.alerts += u16::from(alarm.is_some() && !grouped);
        self.quiet += u16::from(quiet);
        self.skipped += u16::from(!slot.eligible());
        self.adjusted += u16::from(slot.adjusted);
        self.grouped += u16::from(grouped);
        if self.samples.len() >= 3 {
            return;
        }
        let wall = zone.to_datetime(slot.when);
        let mut time = wall.strftime("%H:%M").to_string();
        if slot.moved || slot.adjusted {
            let reason = if slot.moved { "moved" } else { "clock change" };
            time.push_str(&format!(
                " ({reason} from {})",
                slot.wall.strftime("%a %H:%M")
            ));
        }
        if slot.paused {
            time.push_str(" paused");
        } else if slot.skipped {
            time.push_str(" skipped");
        } else if grouped {
            time.push_str(" combined alert");
        } else if quiet {
            match alarm {
                None => time.push_str(" silent"),
                Some(at) => time.push_str(&format!(
                    " alerts {}",
                    zone.to_datetime(at).strftime("%a %H:%M")
                )),
            }
        }
        self.samples.push(time);
    }

    /// Native and DOM clients use the same accessible alternative as the desktop strip.
    pub fn describe(&self) -> String {
        let mut text = self.date.strftime("%a %d %b").to_string();
        if self.slots == 0 {
            return format!("{text} · no times");
        }
        text.push_str(" · ");
        text.push_str(&self.samples.join(", "));
        if self.slots > 3 {
            text.push_str(&format!(" +{}", self.slots - 3));
        }
        for (count, label) in [
            (self.alerts, "alerts"),
            (self.quiet, "in quiet hours"),
            (self.grouped, "combined"),
            (self.adjusted, "clock changes"),
            (self.skipped, "paused or skipped"),
        ] {
            if count > 0 {
                let label = match (count, label) {
                    (1, "alerts") => "alert",
                    (1, "clock changes") => "clock change",
                    _ => label,
                };
                text.push_str(&format!(" · {count} {label}"));
            }
        }
        text
    }
}

impl Editor {
    /// Seven civil days from the local date or the proposed start.
    pub fn forecast(
        &self,
        now: Timestamp,
        device: Uuid,
        shared: bool,
    ) -> Result<Week, &'static str> {
        if self.creation != Creation::Chore {
            return Ok(Week::default());
        }
        let previous = self.prior.as_ref().and_then(|v| v.plan.as_ref());
        let plan = match self.schedule.plan(previous, now, device, shared) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let reminder = match self.schedule.reminder() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let from = plan.from.max(now);
        forecast(&plan.rule, &reminder, from)
    }

    /// Keep text previews compact on a narrow screen.
    pub fn week(
        &self,
        now: Timestamp,
        device: Uuid,
        shared: bool,
    ) -> Result<Vec<String>, &'static str> {
        let week = match self.forecast(now, device, shared) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut text = Vec::with_capacity(8);
        for day in week.days {
            if day.slots > 0 {
                text.push(day.describe());
            }
        }
        if let Some(note) = week.note {
            text.push(note);
        }
        Ok(text)
    }
}

/// Stream bounded pages even for one-minute cadences. Seven local days plus
/// one skipped civil day fit in 32 pages. Collisions retain both occurrence IDs.
fn forecast(rule: &Rule, reminder: &Reminder, from: Timestamp) -> Result<Week, &'static str> {
    let zone = match rule.validate() {
        Ok(value) => value,
        Err(_) => return Err("Check the time zone and recurrence."),
    };
    let first = rule.start.date().max(zone.to_datetime(from).date());
    let mut result = Week {
        cadence: format!("{} · {}", description::cadence(rule), rule.zone),
        ..Week::default()
    };
    let mut last = first;
    for _ in 0..7 {
        result.days.push(Day::new(last));
        last = match last.checked_add(SignedDuration::from_hours(24)) {
            Ok(value) => value,
            Err(_) => return Err("Choose an earlier start date."),
        };
    }
    let (until, _) = match resolve(&zone, last.at(0, 0, 0, 0)) {
        Ok(value) => value,
        Err(_) => return Err("Check the time zone."),
    };
    let mut stream = match rule.expand(Window {
        from,
        until,
        anchor: None,
    }) {
        Ok(value) => value,
        Err(_) => return Err("Check the schedule."),
    };
    let enabled = reminder.enabled && rule.has_alert_times();
    let mut ringing = BTreeSet::new();
    for _ in 0..32 {
        let page = match stream.page(PAGE) {
            Ok(value) => value,
            Err(_) => return Err("Check the schedule."),
        };
        for slot in page {
            let date = zone.to_datetime(slot.when).date();
            let Some(summary) = result.days.iter_mut().find(|row| row.date == date) else {
                continue;
            };
            let fire = if enabled && slot.eligible() {
                match quiet(&zone, reminder, slot.when) {
                    Ok(value) => value,
                    Err(_) => return Err("Check quiet hours."),
                }
            } else {
                None
            };
            let grouped = fire.is_some_and(|instant| !ringing.insert(instant));
            summary.add(slot, &zone, fire, grouped, enabled);
        }
        if stream.finished() {
            break;
        }
    }
    result.note = if !stream.finished() {
        Some("Partial preview. Narrow the cadence for the remaining times.".into())
    } else if result.days.iter().all(|day| day.slots == 0) {
        let next = match rule.upcoming(from, Timestamp::MAX, None, 1) {
            Ok(values) => values,
            Err(_) => return Err("Check the schedule."),
        };
        match next.first() {
            Some(slot) => Some(format!(
                "Next scheduled time · {}",
                zone.to_datetime(slot.when).strftime("%a %d %b %Y %H:%M")
            )),
            None => Some("No future times in this schedule.".into()),
        }
    } else if !enabled {
        Some("No notifications. These times still appear in Today.".into())
    } else if matches!(rule.cadence, Cadence::After { .. }) {
        Some("The following reminder depends on your next check-in.".into())
    } else {
        None
    };
    Ok(result)
}

#[cfg(test)]
#[path = "forecast_tests.rs"]
mod tests;
