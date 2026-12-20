//! Seek to a civil date or absolute ordinal while accounting for overrides.
use super::{
    clock,
    expand::Window,
    rule::{Cadence, Rule},
    slot::Nominal,
};
use crate::Result;
use jiff::{Timestamp, civil::Date, tz::TimeZone};

impl Rule {
    /// Include the prior day for overnight schedules and distant nominal
    /// dates for moved occurrences. A count-limited rule must start at zero.
    pub(super) fn bounds(
        &self,
        window: Window,
        origin: Timestamp,
        zone: &TimeZone,
    ) -> Result<(Date, Date, u64)> {
        let local_from = zone.to_datetime(window.from).date();
        let mut day = match local_from.yesterday() {
            Ok(value) => value,
            Err(_) => local_from,
        };
        let mut last = zone.to_datetime(window.until).date();
        let mut earliest = window.from;
        // A move into the visible interval can originate outside it.
        for change in &self.exceptions {
            if let Some(target) = change.moved_to {
                let (when, _) = match clock::resolve(zone, target) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                if when < window.from || when >= window.until {
                    continue;
                }
                match change.original {
                    Nominal::Wall(dt) => {
                        let first = match dt.date().yesterday() {
                            Ok(value) => value,
                            Err(_) => dt.date(),
                        };
                        day = day.min(first);
                        last = last.max(dt.date());
                    }
                    Nominal::Ordinal(_) => {
                        earliest = origin;
                        last = Date::MAX;
                    }
                    Nominal::After(_) => {}
                }
            }
        }
        if let Some(end) = self.through {
            last = last.min(end);
        }
        if self.count.is_some() {
            day = self.start.date();
            earliest = origin;
        }
        day = day.max(self.start.date());
        let ordinal = match self.cadence {
            Cadence::Interval { minutes, .. } => {
                origin.duration_until(earliest).as_mins().max(0) as u64 / u64::from(minutes)
            }
            _ => 0,
        };
        Ok((day, last, ordinal))
    }
}
