//! Civil selectors and direct date arithmetic for sparse cadences.

use jiff::{
    SignedDuration,
    civil::{Date, DateTime, Time},
};

use super::rule::{Cadence, Missing, Pattern, Period, Rule};
use crate::{Error, Result};

/// Monday is bit zero regardless of the visual week start.
fn weekday(date: Date) -> u8 {
    date.weekday().to_monday_zero_offset() as u8
}

/// Number of calendar days between two local dates.
pub fn days(a: Date, b: Date) -> i64 {
    a.duration_until(b).as_hours() / 24
}

/// Number of days since the beginning of this week.
fn weekday_index(date: Date, week_start: u8) -> i64 {
    (i64::from(weekday(date)) - i64::from(week_start)).rem_euclid(7)
}

/// Calendar grouping for a goal, independent of reminder times.
pub fn period_start(date: Date, period: Period) -> Result<Date> {
    match period {
        Period::Day => Ok(date),
        Period::Week { week_start } if week_start < 7 => {
            let first = match date.checked_add(SignedDuration::from_hours(
                -24 * weekday_index(date, week_start),
            )) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            Ok(first)
        }
        Period::Week { .. } => Err(Error::Invalid("week start")),
    }
}

/// Whether the original day starts a window or contains calendar slots.
pub(super) fn includes(rule: &Rule, day: Date) -> bool {
    let start = rule.start.date();
    if day < start {
        return false;
    }
    match &rule.cadence {
        Cadence::Once => day == start,
        Cadence::Local { days, .. } => days & (1 << weekday(day)) != 0,
        Cadence::Calendar { every, pattern, .. } => {
            matches_calendar(start, day, i64::from(*every), *pattern)
        }
        Cadence::Goal { .. } => true,
        Cadence::After { .. } | Cadence::Interval { .. } => false,
    }
}

/// Match the original calendar selector without drifting after a short month.
fn matches_calendar(start: Date, date: Date, every: i64, pattern: Pattern) -> bool {
    let years = i64::from(date.year()) - i64::from(start.year());
    let months = years * 12 + i64::from(date.month() - start.month());
    let selected = |day: u8, missing: Missing| {
        let day = day as i8;
        date.day() == day
            || (missing == Missing::LastValid
                && day > date.days_in_month()
                && date.day() == date.days_in_month())
    };
    match pattern {
        Pattern::Daily => every == 1 || days(start, date) % every == 0,
        Pattern::Weekly {
            days: mask,
            week_start,
        } => {
            mask & (1 << weekday(date)) != 0
                && (every == 1
                    || ((days(start, date) + weekday_index(start, week_start)) / 7) % every == 0)
        }
        Pattern::Monthly { day, missing } => months % every == 0 && selected(day, missing),
        Pattern::LastWeekday => {
            let last = date.last_of_month();
            let back = weekday(last).saturating_sub(4);
            months % every == 0 && date.day() == last.day() - back as i8
        }
        Pattern::Yearly {
            month,
            day,
            missing,
        } => years % every == 0 && month == date.month() as u8 && selected(day, missing),
    }
}

/// Advance beyond a day with no more times. Jump directly to candidate months and years.
pub(super) fn advance(rule: &Rule, date: Date) -> Result<Option<Date>> {
    if date == Date::MAX || matches!(rule.cadence, Cadence::Once) {
        return Ok(None);
    }
    let start = rule.start.date();
    let years = i32::from(date.year()) - i32::from(start.year());
    if let Cadence::Calendar { pattern, every, .. } = rule.cadence {
        let every = i32::from(every);
        match pattern {
            Pattern::Yearly {
                month,
                day,
                missing,
            } => {
                let year = years - years.rem_euclid(every);
                let year = year + i32::from(start.year());
                let target = calendar_date(year, month, day, missing);
                if target.is_some_and(|next| next > date) {
                    return Ok(target);
                }
                // Gregorian leap patterns repeat at most every 400 candidate years.
                for step in 1..=400 {
                    let year = year + every * step;
                    if year > 9999 {
                        return Ok(None);
                    }
                    if let Some(target) = calendar_date(year, month, day, missing) {
                        return Ok(Some(target));
                    }
                }
                return Ok(None);
            }
            Pattern::Monthly { .. } | Pattern::LastWeekday => {
                let months = years * 12 + i32::from(date.month() - start.month());
                let base = i32::from(start.year()) * 12 + i32::from(start.month()) - 1;
                let mut next = base + months - months.rem_euclid(every);
                for _ in 0..=4800 {
                    if next.div_euclid(12) > 9999 {
                        return Ok(None);
                    }
                    let month = (next.rem_euclid(12) + 1) as u8;
                    let target = match pattern {
                        Pattern::Monthly { day, missing } => {
                            calendar_date(next.div_euclid(12), month, day, missing)
                        }
                        _ => {
                            let first = match Date::new(next.div_euclid(12) as i16, month as i8, 1)
                            {
                                Ok(value) => value,
                                Err(error) => return Err(error.into()),
                            };
                            let last = first.last_of_month();
                            calendar_date(
                                next.div_euclid(12),
                                month,
                                last.day() as u8 - weekday(last).saturating_sub(4),
                                Missing::Skip,
                            )
                        }
                    };
                    if target.is_some_and(|value| value > date) {
                        return Ok(target);
                    }
                    next += every;
                }
                return Ok(None);
            }
            Pattern::Daily if every != 1 => {
                let step = i64::from(every) - days(start, date).rem_euclid(i64::from(every));
                if step > days(date, Date::MAX) {
                    return Ok(None);
                }
                let next = match date.checked_add(SignedDuration::from_hours(24 * step)) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                return Ok(Some(next));
            }
            Pattern::Daily | Pattern::Weekly { .. } => {}
        }
    }
    let tomorrow = match date.tomorrow() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(Some(tomorrow))
}

/// Return no candidate for skipped months or the end of the civil range.
fn calendar_date(year: i32, month: u8, day: u8, missing: Missing) -> Option<Date> {
    if !(-9999..=9999).contains(&year) {
        return None;
    }
    match Date::new(year as i16, month as i8, day as i8) {
        Ok(date) => Some(date),
        Err(_) if missing == Missing::LastValid => match Date::new(year as i16, month as i8, 1) {
            Ok(date) => Some(date.last_of_month()),
            Err(_) => None,
        },
        Err(_) => None,
    }
}

/// Return a time at a fixed offset in the current window, allowing overnight runs.
pub(super) fn candidate(rule: &Rule, date: Date, index: u16) -> Result<Option<DateTime>> {
    let default = |time: Time| {
        if index == 0 {
            Some(date.to_datetime(time))
        } else {
            None
        }
    };
    let by_index = |times: &[Time]| {
        times
            .get(usize::from(index))
            .map(|time| date.to_datetime(*time))
    };
    match &rule.cadence {
        Cadence::Once => Ok(default(rule.start.time())),
        Cadence::Calendar { times, .. } => Ok(by_index(times)),
        Cadence::Goal { reminders, .. } if reminders.is_empty() => Ok(default(rule.start.time())),
        Cadence::Goal { reminders, .. } => Ok(by_index(reminders)),
        Cadence::Local { minutes, end, .. } => {
            let start = date.to_datetime(rule.start.time());
            let span = start
                .duration_until(date.to_datetime(*end))
                .as_mins()
                .rem_euclid(1440);
            let offset = i64::from(index) * i64::from(*minutes);
            if offset >= span {
                return Ok(None);
            }
            let when = match start.checked_add(SignedDuration::from_mins(offset)) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            Ok(Some(when))
        }
        Cadence::After { .. } | Cadence::Interval { .. } => Err(Error::Invalid("calendar cadence")),
    }
}
/// Inclusive start and exclusive end of a civil goal period. Never add fixed hours to a timestamp.
pub fn period_bounds(
    date: Date,
    period: Period,
    zone: &jiff::tz::TimeZone,
) -> Result<(jiff::Timestamp, jiff::Timestamp)> {
    let start = match period_start(date, period) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let days = match period {
        Period::Day => 1,
        Period::Week { .. } => 7,
    };
    let end = match start.checked_add(SignedDuration::from_hours(24 * days)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (from, _) = match super::clock::resolve(zone, start.at(0, 0, 0, 0)) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let (until, _) = match super::clock::resolve(zone, end.at(0, 0, 0, 0)) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok((from, until))
}
