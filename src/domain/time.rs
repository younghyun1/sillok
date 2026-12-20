//! Millisecond UTC instants.
//!
//! Instants are stored as integer milliseconds and exchanged as RFC 3339 UTC
//! strings with millisecond precision (`2026-09-30T01:40:35.773Z`), which keeps
//! event JSON byte-stable and readable in Git diffs.

use std::borrow::Cow;
use std::fmt::{Display, Formatter};

use jiff::Timestamp as Instant;
use serde::de::{Error as DeError, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::SillokError;

/// Millisecond-precision UTC instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(i64);

impl Timestamp {
    /// Returns the current instant.
    pub fn now() -> Self {
        Self::from_datetime(Instant::now())
    }

    /// Wraps raw milliseconds since the Unix epoch.
    pub fn from_millis(value: i64) -> Self {
        Self(value)
    }

    /// Returns raw milliseconds since the Unix epoch.
    pub fn as_millis(self) -> i64 {
        self.0
    }

    /// Floor signed fractions so that −0.1 ms stays in the previous UTC day.
    pub fn from_datetime(value: Instant) -> Self {
        Self(value.as_second() * 1_000 + i64::from(value.subsec_nanosecond()).div_euclid(1_000_000))
    }

    /// The previous reader carried leap seconds into the next minute. Jiff clamps to 59.
    pub(super) fn from_parsed(value: Instant, leap_second: bool) -> Self {
        Self(Self::from_datetime(value).0 + i64::from(leap_second) * 1_000)
    }

    /// Convert a stored instant into Jiff's representable range.
    pub fn to_datetime(self) -> Result<Instant, SillokError> {
        match Instant::from_millisecond(self.0) {
            Ok(value) => Ok(value),
            Err(_) => Err(SillokError::invalid(
                "invalid_timestamp",
                format!("timestamp out of range: {} ms", self.0),
            )),
        }
    }

    /// Parses an RFC 3339 instant with any offset.
    pub fn parse_rfc3339(raw: &str) -> Result<Self, SillokError> {
        let input = match rfc3339_input(raw) {
            Some(input) => input,
            None => {
                return Err(SillokError::invalid(
                    "invalid_timestamp",
                    format!("invalid RFC 3339 timestamp `{raw}`"),
                ));
            }
        };
        match input.parse::<Instant>() {
            Ok(value) => Ok(Self::from_parsed(value, raw.get(17..19) == Some("60"))),
            Err(error) => Err(SillokError::invalid(
                "invalid_timestamp",
                format!("invalid timestamp `{raw}`: {error}"),
            )),
        }
    }

    /// Formats as RFC 3339 UTC with milliseconds; out-of-range values fall
    /// back to raw milliseconds so rendering never fails.
    pub fn to_rfc3339(self) -> String {
        self.to_string()
    }

    /// Returns the `YYYY-MM` UTC month used to bucket sync files.
    pub fn utc_month(self) -> String {
        match self.to_datetime() {
            Ok(value) => value.strftime("%Y-%m").to_string(),
            Err(_) => "invalid".to_string(),
        }
    }
}

impl Display for Timestamp {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self.to_datetime() {
            Ok(value) => write!(f, "{value:.3}"),
            Err(_) => Display::fmt(&self.0, f),
        }
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_str(TimestampVisitor)
    }
}

/// Visit JSON strings without an intermediate owned buffer.
struct TimestampVisitor;

impl Visitor<'_> for TimestampVisitor {
    type Value = Timestamp;

    fn expecting(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str("an RFC 3339 timestamp")
    }

    fn visit_str<E: DeError>(self, raw: &str) -> Result<Timestamp, E> {
        match Timestamp::parse_rfc3339(raw) {
            Ok(value) => Ok(value),
            Err(error) => Err(E::custom(error)),
        }
    }
}

/// Keep the archive grammar narrower than Temporal. Only long fractions need rewriting.
fn rfc3339_input(raw: &str) -> Option<Cow<'_, str>> {
    let suffix = match raw.split_at_checked(19) {
        Some((clock, suffix)) if clock.as_bytes().get(16) == Some(&b':') => suffix,
        _ => return None,
    };
    let offset = match suffix.strip_prefix('.') {
        Some(digits) => {
            let tail = digits.trim_start_matches(|c: char| c.is_ascii_digit());
            if tail.len() == digits.len() {
                return None;
            }
            tail
        }
        None => suffix,
    };
    match offset.as_bytes() {
        [b'Z' | b'z'] => {}
        [b'+' | b'-', tens, ones, b':', _, _] if (*tens, *ones) <= (b'2', b'3') => {}
        _ => return None,
    }
    if suffix.len() - offset.len() > 10 {
        let millis = match raw.get(..23) {
            Some(value) => value,
            None => return None,
        };
        return Some(Cow::Owned(format!("{millis}{offset}")));
    }
    Some(Cow::Borrowed(raw))
}

#[cfg(test)]
mod tests {
    use super::Timestamp;

    #[test]
    fn rfc3339_is_utc_with_millis() {
        let ts = Timestamp::from_millis(1_790_732_435_773);
        assert_eq!(ts.to_rfc3339(), "2026-09-30T01:40:35.773Z");
        assert_eq!(ts.utc_month(), "2026-09");
    }

    #[test]
    fn parse_accepts_offsets() {
        let parsed = Timestamp::parse_rfc3339("2026-09-29T19:40:35.773-06:00");
        assert!(matches!(parsed, Ok(ts) if ts.as_millis() == 1_790_732_435_773));
    }

    #[test]
    fn previous_release_precision_and_offsets() {
        for (input, expected) in [
            ("1969-12-31T23:59:59.9999Z", "1969-12-31T23:59:59.999Z"),
            ("1969-12-31T23:59:58.999999999Z", "1969-12-31T23:59:58.999Z"),
            ("2016-12-31T23:59:60Z", "2017-01-01T00:00:00.000Z"),
            (
                "2016-12-31T23:59:59.123456789123Z",
                "2016-12-31T23:59:59.123Z",
            ),
            ("2026-01-01T00:00:00+23:59", "2025-12-31T00:01:00.000Z"),
        ] {
            assert!(
                matches!(Timestamp::parse_rfc3339(input), Ok(value) if value.to_rfc3339() == expected),
                "{input}"
            );
        }
        assert_eq!(
            Timestamp::from_millis(i64::MAX).to_rfc3339(),
            i64::MAX.to_string()
        );
        assert_eq!(Timestamp::from_millis(i64::MIN).utc_month(), "invalid");
    }

    #[test]
    fn reject_non_archive_temporal_forms() {
        for raw in [
            "2026-01-01T12:00Z",
            "2026-01-01T12:00:00+0100",
            "2026-01-01T12:00:00.5",
            "2026-01-01T12:00:00+24:00",
            "2026-01-01T12:00:00Z[UTC]",
        ] {
            assert!(
                matches!(Timestamp::parse_rfc3339(raw), Err(error) if error.code() == "invalid_timestamp")
            );
        }
    }

    #[test]
    fn serde_roundtrip() -> Result<(), serde_json::Error> {
        let ts = Timestamp::from_millis(42);
        let encoded = match serde_json::to_string(&ts) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let decoded: Timestamp = match serde_json::from_str(&encoded) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(decoded, ts);
        Ok(())
    }
}
