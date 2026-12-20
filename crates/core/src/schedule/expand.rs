//! Bounded resumable enumeration. Storage and preview share this implementation.

use super::{
    calendar, clock,
    rule::{Cadence, Rule},
    slot::{Anchor, Nominal, Slot},
};
use crate::{Error, Result};
use jiff::{SignedDuration, Timestamp, civil::Date, tz::TimeZone};

pub const PAGE: usize = 512;
const WORK: usize = 4096;

/// Half-open range in absolute time. The caller supplies any previous accepted outcome.
#[derive(Debug, Copy, Clone)]
pub struct Window {
    pub from: Timestamp,
    pub until: Timestamp,
    pub anchor: Option<Anchor>,
}

/// A cursor borrows the exact validated rule. No caller-provided unchecked offsets.
pub struct Expansion<'r> {
    rule: &'r Rule,
    clock: clock::Resolver,
    window: Window,
    day: Date,
    last: Date,
    origin: Timestamp,
    index: u16,
    ordinal: u64,
    seen: u32,
    finished: bool,
}

impl Rule {
    /// Seek to the first applicable day. Limited-count rules also count earlier nominal slots.
    pub fn expand(&self, window: Window) -> Result<Expansion<'_>> {
        if window.from >= window.until {
            return Err(Error::Invalid("time window"));
        }
        let zone = match self.validate() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let (origin, _) = match clock::resolve(&zone, self.start) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let window = match self.resume {
            Some(at) => Window {
                from: window.from.max(at),
                ..window
            },
            None => window,
        };
        let (day, last, ordinal) = match self.bounds(window, origin, &zone) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Expansion {
            rule: self,
            clock: clock::Resolver::new(zone),
            window,
            day,
            last,
            origin,
            index: 0,
            ordinal,
            seen: 0,
            finished: window.from >= window.until,
        })
    }
}

impl Expansion<'_> {
    /// Borrow the validated zone for period and progress calculations.
    pub fn zone(&self) -> &TimeZone {
        self.clock.zone()
    }

    /// A page can be empty if bounded search has not yet reached the next opportunity.
    pub fn finished(&self) -> bool {
        self.finished
    }

    /// Produce at most 512 nominal slots, using a separate cap on candidate work.
    pub fn page(&mut self, limit: usize) -> Result<Vec<Slot>> {
        if !(1..=PAGE).contains(&limit) {
            return Err(Error::Limit);
        }
        let mut slots = Vec::with_capacity(limit.min(32));
        for _ in 0..WORK {
            if self.finished || slots.len() == limit {
                break;
            }
            if self.rule.count.is_some_and(|count| self.seen >= count) {
                self.finished = true;
                break;
            }
            let mut slot = match self.next_candidate() {
                Ok(Some(slot)) => slot,
                Ok(None) => continue,
                Err(error) => return Err(error),
            };
            if self
                .rule
                .through
                .is_some_and(|date| slot.wall.date() > date)
            {
                self.finished = true;
                break;
            }
            self.seen = self.seen.saturating_add(1);
            if let Ok(index) = self
                .rule
                .exceptions
                .binary_search_by_key(&slot.nominal, |item| item.original)
                && let Some(change) = self.rule.exceptions.get(index)
            {
                match change.moved_to {
                    None => slot.skipped = true,
                    Some(target) => {
                        let (when, adjusted, offset) = match self.clock.resolve(target) {
                            Ok(value) => value,
                            Err(error) => return Err(error),
                        };
                        slot.when = when;
                        slot.offset_seconds = offset.seconds();
                        slot.adjusted = adjusted;
                        slot.moved = true;
                    }
                }
            }
            if slot.when >= self.window.from && slot.when < self.window.until {
                slots.push(slot);
            }
        }
        slots.sort_unstable_by_key(|slot| (slot.when, slot.nominal));
        Ok(slots)
    }

    /// Evaluate just one candidate. Even filtered intervals consume a work unit.
    fn next_candidate(&mut self) -> Result<Option<Slot>> {
        let (nominal, wall, when, adjusted, offset) = match self.rule.cadence {
            Cadence::Interval { minutes, within } => {
                let ordinal = self.ordinal;
                let offset = match i64::try_from(ordinal)
                    .ok()
                    .and_then(|n| n.checked_mul(i64::from(minutes)))
                {
                    Some(value)
                        if value <= self.origin.duration_until(Timestamp::MAX).as_mins() =>
                    {
                        value
                    }
                    _ => {
                        self.finished = true;
                        return Ok(None);
                    }
                };
                self.ordinal += 1;
                let when = match self.origin.checked_add(SignedDuration::from_mins(offset)) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                let offset = self.clock.zone().to_offset(when);
                let wall = offset.to_datetime(when);
                if when >= self.window.until && !self.rule.has_later_move(ordinal)
                    || wall.date() > self.last
                {
                    self.finished = true;
                    return Ok(None);
                }
                if within.is_some_and(|hours| !hours.contains(wall.time())) {
                    return Ok(None);
                }
                (Nominal::Ordinal(ordinal), wall, when, false, offset)
            }
            Cadence::After { minutes } => {
                self.finished = true;
                let (key, when) = match self.window.anchor {
                    None => (None, self.origin),
                    Some(previous) => {
                        if self
                            .rule
                            .count
                            .is_some_and(|limit| previous.closed >= limit)
                        {
                            return Ok(None);
                        }
                        let next = match previous
                            .at
                            .checked_add(SignedDuration::from_mins(i64::from(minutes)))
                        {
                            Ok(value) => value,
                            Err(error) => return Err(error.into()),
                        };
                        (Some(previous.action), next)
                    }
                };
                let offset = self.clock.zone().to_offset(when);
                (
                    Nominal::After(key),
                    offset.to_datetime(when),
                    when,
                    false,
                    offset,
                )
            }
            _ => {
                if self.day > self.last {
                    self.finished = true;
                    return Ok(None);
                }
                let candidate = if self.index != 0 || calendar::includes(self.rule, self.day) {
                    match calendar::candidate(self.rule, self.day, self.index) {
                        Ok(value) => value,
                        Err(error) => return Err(error),
                    }
                } else {
                    None
                };
                let wall = match candidate {
                    Some(value) => value,
                    None => {
                        self.index = 0;
                        match calendar::advance(self.rule, self.day) {
                            Ok(Some(day)) => self.day = day,
                            Ok(None) => self.finished = true,
                            Err(error) => return Err(error),
                        }
                        return Ok(None);
                    }
                };
                self.index += 1;
                if wall < self.rule.start {
                    return Ok(None);
                }
                let (when, adjusted, offset) = match self.clock.resolve(wall) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                (Nominal::Wall(wall), wall, when, adjusted, offset)
            }
        };
        let paused = self
            .rule
            .pauses
            .iter()
            .any(|p| (p.from..=p.through).contains(&wall.date()));
        Ok(Some(Slot {
            nominal,
            wall,
            when,
            adjusted,
            paused,
            offset_seconds: offset.seconds(),
            skipped: false,
            moved: false,
        }))
    }
}
