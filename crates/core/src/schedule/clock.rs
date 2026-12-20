//! Schedule time policy. Ambiguities in manual CLI input follow a different policy.

use crate::{Error, Result};
use jiff::{
    Timestamp,
    civil::DateTime,
    tz::{AmbiguousOffset, TimeZone},
};

/// Return the earlier fold and the first real instant following a gap, even a skipped day.
pub fn resolve(zone: &TimeZone, wall: DateTime) -> Result<(Timestamp, bool)> {
    let local = zone.to_ambiguous_timestamp(wall);
    let gap = matches!(local.offset(), AmbiguousOffset::Gap { .. });
    let adjusted = !matches!(local.offset(), AmbiguousOffset::Unambiguous { .. });
    let earlier = match local.earlier() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if gap {
        return match zone.following(earlier).next() {
            Some(transition) => Ok((transition.timestamp(), true)),
            None => Err(Error::Invalid("timezone transition")),
        };
    }
    Ok((earlier, adjusted))
}

/// Exact epoch conversion at millisecond resolution, including negative fractions.
pub fn millis(value: Timestamp) -> i64 {
    value.as_second() * 1_000 + i64::from(value.subsec_nanosecond()).div_euclid(1_000_000)
}

/// Quiet times are civil times in the schedule zone, including overnight boundaries.
pub fn quiet(
    zone: &TimeZone,
    settings: &crate::task::Reminder,
    when: Timestamp,
) -> Result<Option<Timestamp>> {
    let local = zone.to_datetime(when);
    let hours = match settings.quiet {
        Some(value) if value.contains(local.time()) => value,
        _ => return Ok(Some(when)),
    };
    if !settings.defer {
        return Ok(None);
    }
    let date = if local.time() >= hours.end {
        let value = match local.date().tomorrow() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        value
    } else {
        local.date()
    };
    let (until, _) = match resolve(zone, date.to_datetime(hours.end)) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok((until > when).then_some(until))
}
