//! IANA timezone handling for day windows and naive timestamp parsing.
//!
//! Days are not stored; a day is the half-open instant range between two
//! local midnights in the zone chosen at query time (`--tz`, then
//! `SILLOK_TZ`, then the system zone).

use jiff::civil::{Date, DateTime};
use jiff::tz::{AmbiguousOffset, TimeZone};

use crate::domain::time::Timestamp;
use crate::error::SillokError;

/// Naive timestamp layouts accepted after RFC 3339.
const NAIVE_FORMATS: [&str; 4] = [
    "%Y-%m-%dT%H:%M:%S",
    "%Y-%m-%d %H:%M:%S",
    "%Y-%m-%dT%H:%M",
    "%Y-%m-%d %H:%M",
];

/// A resolved IANA timezone.
#[derive(Debug)]
pub struct Zone {
    tz: TimeZone,
}

impl Zone {
    /// UTC, used when the system zone cannot be determined.
    pub fn utc() -> Self {
        Self { tz: TimeZone::UTC }
    }

    /// Resolves an explicit zone name, or the system zone when absent.
    ///
    /// Returns a warning instead of failing when the system zone is unknown,
    /// because day views must still work on minimal containers.
    pub fn resolve(name: Option<&str>) -> Result<(Self, Option<String>), SillokError> {
        match name {
            Some(raw) => match TimeZone::get(raw.trim()) {
                Ok(tz) if tz.iana_name().is_some() => Ok((Self { tz }, None)),
                Ok(_) | Err(_) => Err(SillokError::invalid(
                    "invalid_timezone",
                    format!("invalid timezone `{raw}`"),
                )),
            },
            None => match TimeZone::try_system() {
                Ok(tz) if tz.iana_name().is_some() => Ok((Self { tz }, None)),
                Ok(_) => Ok((
                    Self::utc(),
                    Some("system timezone is unnamed, using UTC".into()),
                )),
                Err(error) => Ok((
                    Self::utc(),
                    Some(format!(
                        "could not read system timezone ({error}), using UTC"
                    )),
                )),
            },
        }
    }

    /// Returns the IANA name.
    pub fn name(&self) -> &str {
        match self.tz.iana_name() {
            Some(name) => name,
            None => "UTC",
        }
    }

    /// Parses RFC 3339 (offset kept) or a naive local time in this zone.
    pub fn parse_instant(&self, raw: &str) -> Result<Timestamp, SillokError> {
        let trimmed = raw.trim();
        if trimmed.len() >= 20 {
            return Timestamp::parse_rfc3339(trimmed);
        }
        for format in NAIVE_FORMATS {
            match DateTime::strptime(format, trimmed) {
                Ok(naive) => return self.local_to_instant(naive, trimmed),
                Err(_) => continue,
            }
        }
        match Date::strptime("%Y-%m-%d", trimmed) {
            Ok(date) => return self.start_of(date),
            Err(_) => {}
        }
        Err(SillokError::invalid(
            "invalid_timestamp",
            format!("invalid timestamp `{raw}`; use RFC 3339 or YYYY-MM-DDTHH:MM:SS"),
        ))
    }

    /// Parses a `YYYY-MM-DD` calendar date.
    pub fn parse_date(&self, raw: &str) -> Result<Date, SillokError> {
        match Date::strptime("%Y-%m-%d", raw.trim()) {
            Ok(date) => Ok(date),
            Err(error) => Err(SillokError::invalid(
                "invalid_date",
                format!("invalid date `{raw}`: {error}"),
            )),
        }
    }

    /// Returns the local calendar date of an instant.
    pub fn date_of(&self, ts: Timestamp) -> Result<Date, SillokError> {
        match ts.to_datetime() {
            Ok(value) => Ok(self.tz.to_datetime(value).date()),
            Err(error) => Err(error),
        }
    }

    /// Returns the half-open instant window `[start, end)` of a local date.
    pub fn day_window(&self, date: Date) -> Result<(Timestamp, Timestamp), SillokError> {
        let start = match self.start_of(date) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let next = match date.tomorrow() {
            Ok(value) => value,
            Err(_) => {
                return Err(SillokError::invalid(
                    "invalid_date",
                    format!("date `{date}` is out of range"),
                ));
            }
        };
        match self.start_of(next) {
            Ok(end) => Ok((start, end)),
            Err(error) => Err(error),
        }
    }

    /// Formats an instant as local wall-clock time for human output.
    pub fn format_human(&self, ts: Timestamp) -> String {
        match ts.to_datetime() {
            Ok(value) => self
                .tz
                .to_datetime(value)
                .strftime("%Y-%m-%d %H:%M")
                .to_string(),
            Err(_) => ts.to_rfc3339(),
        }
    }

    /// First instant of a local date. Zones that skip midnight for DST (for
    /// example America/Santiago) start the day at the first valid hour.
    fn start_of(&self, date: Date) -> Result<Timestamp, SillokError> {
        for hour in 0..24 {
            let local = self.tz.to_ambiguous_timestamp(date.at(hour, 0, 0, 0));
            if matches!(local.offset(), AmbiguousOffset::Gap { .. }) {
                continue;
            }
            match local.earlier() {
                Ok(value) => return Ok(Timestamp::from_datetime(value)),
                Err(error) => return Err(SillokError::invalid("invalid_date", error.to_string())),
            }
        }
        Err(SillokError::invalid(
            "invalid_date",
            format!("date `{date}` has no valid local time in {}", self.name()),
        ))
    }

    /// CLI input requires an explicit offset when the clock repeats.
    fn local_to_instant(&self, naive: DateTime, raw: &str) -> Result<Timestamp, SillokError> {
        let local = self.tz.to_ambiguous_timestamp(naive);
        match local.offset() {
            AmbiguousOffset::Unambiguous { .. } => match local.unambiguous() {
                Ok(value) => Ok(Timestamp::from_parsed(value, raw.ends_with(":60"))),
                Err(error) => Err(SillokError::invalid("invalid_timestamp", error.to_string())),
            },
            AmbiguousOffset::Fold { .. } => Err(SillokError::invalid(
                "ambiguous_timestamp",
                format!("`{raw}` is ambiguous in {}; add an offset", self.name()),
            )),
            AmbiguousOffset::Gap { .. } => Err(SillokError::invalid(
                "invalid_timestamp",
                format!("`{raw}` does not exist in {}", self.name()),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Zone;

    fn zone(name: &str) -> Zone {
        match Zone::resolve(Some(name)) {
            Ok((value, _)) => value,
            Err(_) => Zone::utc(),
        }
    }

    #[test]
    fn day_window_spans_a_dst_change() -> Result<(), crate::error::SillokError> {
        let denver = zone("America/Denver");
        let date = match denver.parse_date("2026-03-08") {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let (start, end) = match denver.day_window(date) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(end.as_millis() - start.as_millis(), 23 * 3_600_000);
        Ok(())
    }

    #[test]
    fn naive_times_use_the_zone() {
        let seoul = zone("Asia/Seoul");
        let parsed = seoul.parse_instant("2026-05-13T21:30:00");
        assert!(matches!(parsed, Ok(ts) if ts.to_rfc3339() == "2026-05-13T12:30:00.000Z"));
    }

    #[test]
    fn rfc3339_keeps_its_offset() {
        let seoul = zone("Asia/Seoul");
        let parsed = seoul.parse_instant("2026-05-13T21:30:00Z");
        assert!(matches!(parsed, Ok(ts) if ts.to_rfc3339() == "2026-05-13T21:30:00.000Z"));
    }

    #[test]
    fn nonexistent_local_time_is_rejected() {
        let denver = zone("America/Denver");
        let parsed = denver.parse_instant("2026-03-08T02:30:00");
        assert!(matches!(parsed, Err(error) if error.code() == "invalid_timestamp"));
    }

    #[test]
    fn transition_windows_and_skipped_days() -> Result<(), crate::error::SillokError> {
        for (name, day, minutes) in [
            ("America/Denver", "2026-11-01", 1_500),
            ("Australia/Lord_Howe", "2026-04-05", 1_470),
            ("America/Santiago", "2024-09-08", 1_380),
        ] {
            let zone = zone(name);
            let date = match zone.parse_date(day) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let (start, end) = match zone.day_window(date) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            assert_eq!(end.as_millis() - start.as_millis(), minutes * 60_000);
        }
        assert!(
            matches!(zone("Pacific/Apia").parse_instant("2011-12-30"), Err(error) if error.code() == "invalid_date")
        );
        Ok(())
    }

    #[test]
    fn repeated_clock_requires_an_explicit_offset() {
        let denver = zone("America/Denver");
        assert!(
            matches!(denver.parse_instant("2026-11-01T01:30"), Err(error) if error.code() == "ambiguous_timestamp")
        );
        let early = denver.parse_instant("2026-11-01T01:30:00-06:00");
        let late = denver.parse_instant("2026-11-01T01:30:00-07:00");
        assert!(matches!((early,late), (Ok(a), Ok(b)) if b.as_millis()-a.as_millis()==3_600_000));
    }

    #[test]
    fn local_leap_second_carries_into_next_day() {
        assert!(
            matches!(Zone::utc().parse_instant("2016-12-31 23:59:60"), Ok(value) if value.to_rfc3339() == "2017-01-01T00:00:00.000Z")
        );
    }

    #[test]
    fn unknown_zone_is_rejected() {
        let parsed = Zone::resolve(Some("Mars/Olympus"));
        assert!(matches!(parsed, Err(error) if error.code() == "invalid_timezone"));
    }
}
