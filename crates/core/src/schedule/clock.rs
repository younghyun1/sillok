//! Schedule time policy. Ambiguities in manual CLI input follow a different policy.

use crate::{Error, Result};
use jiff::{
    Timestamp,
    civil::DateTime,
    tz::{AmbiguousOffset, Offset, TimeZone},
};

/// Return the earlier fold and the first real instant following a gap, even a skipped day.
pub fn resolve(zone: &TimeZone, wall: DateTime) -> Result<(Timestamp, bool)> {
    match resolve_offset(zone, wall) {
        Ok((when, adjusted, _)) => Ok((when, adjusted)),
        Err(error) => Err(error),
    }
}

/// Keep the chosen offset from the same lookup that resolved the instant.
fn resolve_offset(zone: &TimeZone, wall: DateTime) -> Result<(Timestamp, bool, Offset)> {
    let local = zone.to_ambiguous_timestamp(wall);
    let earlier = match local.earlier() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match local.offset() {
        AmbiguousOffset::Unambiguous { offset } => Ok((earlier, false, offset)),
        AmbiguousOffset::Fold { before, .. } => Ok((earlier, true, before)),
        AmbiguousOffset::Gap { .. } => match zone.following(earlier).next() {
            Some(transition) => Ok((transition.timestamp(), true, transition.offset())),
            None => Err(Error::Invalid("timezone transition")),
        },
    }
}

/// One known interval per expansion. Nothing survives a rule or timezone change.
pub(super) struct Resolver {
    zone: TimeZone,
    range: Option<(DateTime, DateTime, Offset)>,
    warmup: u8,
}

impl Resolver {
    /// Short previews rarely reuse a transition lookup. Let them go straight to Jiff.
    pub(super) fn new(zone: TimeZone) -> Self {
        Self {
            zone,
            range: None,
            warmup: 4,
        }
    }

    pub(super) fn zone(&self) -> &TimeZone {
        &self.zone
    }

    /// Reuse an offset only between an unambiguous wall time and the next
    /// transition. The earlier of the two local boundaries excludes the entire
    /// gap or fold. Backward moves also take the normal resolution path.
    pub(super) fn resolve(&mut self, wall: DateTime) -> Result<(Timestamp, bool, Offset)> {
        if let Some((from, until, offset)) = self.range
            && wall >= from
            && wall < until
        {
            return match offset.to_timestamp(wall) {
                Ok(when) => Ok((when, false, offset)),
                Err(error) => Err(error.into()),
            };
        }
        let (when, adjusted, offset) = match resolve_offset(&self.zone, wall) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if self.warmup != 0 {
            self.warmup -= 1;
        } else if !adjusted {
            let until = match self.zone.following(when).next() {
                Some(next) => {
                    let boundary = next.timestamp();
                    offset
                        .to_datetime(boundary)
                        .min(next.offset().to_datetime(boundary))
                }
                None => DateTime::MAX,
            };
            self.range = Some((wall, until, offset));
        }
        Ok((when, adjusted, offset))
    }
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
        match local.date().tomorrow() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        }
    } else {
        local.date()
    };
    let (until, _) = match resolve(zone, date.to_datetime(hours.end)) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok((until > when).then_some(until))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::{SignedDuration, civil::date};

    /// The direct Jiff policy remains the oracle, including the exact transition
    /// timestamp, the earlier side of a fold and adjustment of an entire skipped day.
    fn reference(zone: &TimeZone, wall: DateTime) -> Result<(Timestamp, bool, Offset)> {
        let local = zone.to_ambiguous_timestamp(wall);
        let earlier = match local.earlier() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let adjusted = !matches!(local.offset(), AmbiguousOffset::Unambiguous { .. });
        let when = if matches!(local.offset(), AmbiguousOffset::Gap { .. }) {
            match zone.following(earlier).next() {
                Some(next) => next.timestamp(),
                None => return Err(Error::Invalid("timezone transition")),
            }
        } else {
            earlier
        };
        Ok((when, adjusted, zone.to_offset(when)))
    }

    #[test]
    fn cached_offsets_agree_with_direct_civil_resolution() -> Result<()> {
        for (name, day) in [
            ("America/Denver", date(2026, 3, 8)),
            ("America/Denver", date(2026, 11, 1)),
            ("America/Denver", date(2080, 11, 3)),
            ("Australia/Lord_Howe", date(2026, 4, 5)),
            ("Australia/Lord_Howe", date(2026, 10, 4)),
            ("Pacific/Apia", date(2011, 12, 30)),
            ("Asia/Kathmandu", date(1986, 1, 1)),
            ("UTC", date(1969, 12, 31)),
        ] {
            let zone = match TimeZone::get(name) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let mut resolver = Resolver::new(zone);
            let date = day.at(0, 0, 0, 0);
            for minutes in (-1440..2880).chain((-1450..2880).rev().step_by(23)) {
                let wall = match date.checked_add(SignedDuration::from_mins(minutes)) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                let direct = match reference(resolver.zone(), wall) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                let actual = match resolver.resolve(wall) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                assert_eq!(actual, direct, "{name} {wall}");
            }
        }
        Ok(())
    }
}
