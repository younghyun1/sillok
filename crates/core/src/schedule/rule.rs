//! Rules contain no alarm preference or presentation state. Either can change without rekeying a slot.

use jiff::civil::{Date, DateTime, Time};
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use super::slot::Nominal;
use crate::{Error, Result};

/// Seven low bits, Monday first.
pub const EVERY_DAY: u8 = 0x7f;
pub const WEEKDAYS: u8 = 0x1f;
pub const MAX_MINUTES: u32 = 5_270_400;

/// When a calendar month has no matching day.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Missing {
    Skip,
    LastValid,
}

/// Calendar selectors are interpreted in the named zone.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pattern {
    Daily,
    Weekly {
        days: u8,
        week_start: u8,
    },
    Monthly {
        day: u8,
        missing: Missing,
    },
    LastWeekday,
    Yearly {
        month: u8,
        day: u8,
        missing: Missing,
    },
}

/// Flexible goals count check-ins within one period.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Period {
    Day,
    Week { week_start: u8 },
}

/// Half-open hours. An earlier end explicitly spans midnight.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hours {
    pub start: Time,
    pub end: Time,
}

impl Hours {
    /// Membership works across midnight without moving the nominal instant.
    pub fn contains(self, time: Time) -> bool {
        if self.start < self.end {
            time >= self.start && time < self.end
        } else {
            time >= self.start || time < self.end
        }
    }
}

/// Dates and times are civil except for elapsed intervals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type", deny_unknown_fields)]
pub enum Cadence {
    Once,
    Interval {
        minutes: u32,
        within: Option<Hours>,
    },
    Local {
        minutes: u16,
        days: u8,
        end: Time,
    },
    Calendar {
        every: u16,
        pattern: Pattern,
        times: Vec<Time>,
    },
    After {
        minutes: u32,
    },
    Goal {
        target: u32,
        period: Period,
        reminders: Vec<Time>,
    },
}

/// Inclusive dates that count neither as misses nor as future alarms.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pause {
    pub from: Date,
    pub through: Date,
}

/// Exceptions refer to the original slot, even after a move.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exception {
    pub original: Nominal,
    pub moved_to: Option<DateTime>,
}

/// A complete schedule revision. Count applies before exceptions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub start: DateTime,
    pub zone: String,
    pub cadence: Cadence,
    /// Exclude elapsed wall slots after a confirmed clock change without resetting the original count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<jiff::Timestamp>,
    #[serde(default)]
    pub through: Option<Date>,
    #[serde(default)]
    pub count: Option<u32>,
    #[serde(default)]
    pub pauses: Vec<Pause>,
    #[serde(default)]
    pub exceptions: Vec<Exception>,
}

impl Rule {
    /// Construct an unlimited rule. Validate again at each trust boundary.
    pub fn new(start: DateTime, zone: String, cadence: Cadence) -> Self {
        Self {
            start,
            zone,
            cadence,
            resume: None,
            through: None,
            count: None,
            pauses: Vec::new(),
            exceptions: Vec::new(),
        }
    }

    /// Reject malformed, ambiguous and unbounded input before any search.
    pub fn validate(&self) -> Result<TimeZone> {
        if self.zone.len() > 128
            || self.zone.is_empty()
            || self.through.is_some_and(|end| end < self.start.date())
            || matches!(self.count, Some(0 | 100_001..))
            || !minute(self.start.time())
        {
            return Err(Error::Invalid("schedule boundaries"));
        }
        if self.pauses.len() > 128 || self.exceptions.len() > 256 {
            return Err(Error::Limit);
        }
        if self.pauses.iter().any(|pause| pause.from > pause.through)
            || self
                .exceptions
                .iter()
                .any(|entry| entry.moved_to.is_some_and(|dt| !minute(dt.time())))
            || !self
                .exceptions
                .windows(2)
                .all(|pair| matches!(pair, [a,b] if a.original < b.original))
        {
            return Err(Error::Invalid("overrides"));
        }
        let valid = match &self.cadence {
            Cadence::Once => true,
            Cadence::Interval { minutes, within } => {
                (1..=MAX_MINUTES).contains(minutes)
                    && within.is_none_or(|h| h.start != h.end && minute(h.start) && minute(h.end))
            }
            Cadence::After { minutes } => (1..=MAX_MINUTES).contains(minutes),
            Cadence::Local { minutes, days, end } => {
                (1..=1440).contains(minutes)
                    && valid_mask(*days)
                    && minute(*end)
                    && *end != self.start.time()
            }
            Cadence::Calendar {
                every,
                pattern,
                times,
            } => {
                (1..=100).contains(every)
                    && valid_pattern(*pattern)
                    && !times.is_empty()
                    && valid_times(times)
            }
            Cadence::Goal {
                target,
                period,
                reminders,
            } => {
                (1..=1_000_000).contains(target)
                    && !matches!(period, Period::Week { week_start: 7.. })
                    && valid_times(reminders)
            }
        };
        if !valid {
            return Err(Error::Invalid("cadence"));
        }
        let zone = match TimeZone::get(&self.zone) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if zone.iana_name().is_none() {
            return Err(Error::Invalid("named timezone"));
        }
        Ok(zone)
    }
}

/// A bit for at least one real day, without a spare high bit.
fn valid_mask(mask: u8) -> bool {
    (1..=EVERY_DAY).contains(&mask)
}

/// Sub-minute times are outside the versioned format.
fn minute(time: Time) -> bool {
    time.second() == 0 && time.subsec_nanosecond() == 0
}

/// Keep each day strictly ordered and forbid duplicate nominal instants.
fn valid_times(times: &[Time]) -> bool {
    times.len() <= 96
        && times.iter().copied().all(minute)
        && times.windows(2).all(|pair| matches!(pair,[a,b] if a < b))
}

/// A leap year gives the upper day limit for yearly selectors.
fn valid_pattern(pattern: Pattern) -> bool {
    match pattern {
        Pattern::Daily | Pattern::LastWeekday => true,
        Pattern::Weekly { days, week_start } => valid_mask(days) && week_start < 7,
        Pattern::Monthly { day, .. } => (1..=31).contains(&day),
        Pattern::Yearly {
            month,
            day,
            missing,
        } => {
            if !(1..=31).contains(&day) || !(1..=12).contains(&month) {
                return false;
            }
            missing == Missing::LastValid || Date::new(2000, month as i8, day as i8).is_ok()
        }
    }
}
