//! Bounded alarm selection, coalescing a sleep gap and respecting personal snoozes.

use super::evidence::Series;
use crate::error::SillokError as Error;
use jiff::{SignedDuration, Timestamp, tz::TimeZone};
use rusqlite::Connection;
use sillok_core::{
    Error as Domain,
    action::{Action, Outcome},
    client::Ref,
    schedule::{calendar, clock::resolve, expand::Window, rule::Cadence, slot::Slot},
    task::{Plan, Reminder},
};
use uuid::Uuid;

/// The exact frozen resolution accompanies a claim all the way to the OS callback.
#[derive(Copy, Clone)]
pub(crate) struct Alarm {
    pub slot: Slot,
    pub fire: Timestamp,
    pub revision: Uuid,
}

/// Half-open effective interval for a single revision.
pub(crate) struct Search {
    pub key: Ref,
    pub revision: Uuid,
    pub account: Uuid,
    pub now: Timestamp,
    pub since: Timestamp,
    pub until: Timestamp,
}

impl Search {
    /// Choose the newest eligible past alarm, otherwise the earliest future one.
    pub(crate) fn choose(
        &self,
        conn: &Connection,
        plan: &Plan,
        reminder: &Reminder,
    ) -> Result<Option<Alarm>, Error> {
        if self.since >= self.until {
            return Ok(None);
        }
        let member = match plan.assignment.member(self.account) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let series = Series::new(self.key.archive, self.revision, member);
        let zone = match plan.rule.validate() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut best = None;
        let snooze = match series.snooze(conn, self.since) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if let Some(action) = snooze
            && let Outcome::Snooze { until } = action.outcome
            && until < self.until
        {
            let fire = match quiet(&zone, reminder, until) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if let Some(fire) = fire
                && fire < self.until
            {
                best = Some(Alarm {
                    slot: action.slot,
                    fire,
                    revision: self.revision,
                });
            }
        }
        let anchor = if matches!(plan.rule.cadence, Cadence::After { .. }) {
            let value = match series.anchor(conn, None) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            value
        } else {
            None
        };
        let mut cursor = match plan.rule.expand(Window {
            from: self.since,
            until: self.until,
            anchor,
        }) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut goal = None;
        for _ in 0..64 {
            let slots = match cursor.page(
                if matches!(
                    plan.rule.cadence,
                    Cadence::Interval { .. } | Cadence::Local { .. }
                ) {
                    128
                } else {
                    8
                },
            ) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let (from, last) = match (slots.first(), slots.last()) {
                (Some(a), Some(b)) => (a.when, b.when),
                _ if cursor.finished() => break,
                _ => continue,
            };
            let until = match last.checked_add(SignedDuration::from_millis(1)) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let winners = match series.range(conn, from, until, 512) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            for slot in slots {
                if !slot.eligible() {
                    continue;
                }
                if let Cadence::Goal { period, target, .. } = plan.rule.cadence {
                    let day = slot.wall.date();
                    let (start, end) = match calendar::period_bounds(day, period, &zone) {
                        Ok(value) => value,
                        Err(error) => return Err(error.into()),
                    };
                    if goal.is_none_or(|(old, _)| old != start) {
                        let total = match series.total(conn, start, end) {
                            Ok(value) => value,
                            Err(error) => return Err(error),
                        };
                        goal = Some((start, total));
                    }
                    if goal.is_some_and(|(_, total)| total >= u64::from(target)) {
                        continue;
                    }
                }
                let winner = winners
                    .iter()
                    .find_map(|(op, _)| (op.key.nominal == slot.nominal).then_some(op));
                let when = match scheduled(slot, winner) {
                    Some(value) => value,
                    None => continue,
                };
                let fire = match quiet(&zone, reminder, when) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                let fire = match fire {
                    Some(value) if value < self.until => value,
                    _ => continue,
                };
                let candidate = Alarm {
                    slot,
                    fire,
                    revision: self.revision,
                };
                if best.is_none_or(|prior| better(candidate, prior, self.now)) {
                    best = Some(candidate);
                }
                if slot.when > self.now && best.is_some_and(|alarm| alarm.fire <= slot.when) {
                    return Ok(best);
                }
            }
            if cursor.finished() {
                return Ok(best);
            }
        }
        if cursor.finished() || best.is_some() {
            Ok(best)
        } else {
            Err(Domain::Limit.into())
        }
    }
}

/// One reminder per opportunity. A flexible goal can still accept further manual check-ins.
fn scheduled(slot: Slot, winner: Option<&Action>) -> Option<Timestamp> {
    match winner.map(|op| op.outcome) {
        Some(Outcome::Snooze { until }) => Some(until),

        Some(Outcome::Skip | Outcome::Done { .. }) => None,
        None | Some(Outcome::Undo) => Some(slot.when),
    }
}

/// If several nominal slots fall in a clock gap, only the last actionable one rings.
fn better(next: Alarm, previous: Alarm, now: Timestamp) -> bool {
    match (next.fire <= now, previous.fire <= now) {
        (true, false) => true,
        (false, true) => false,
        (true, true) => (next.fire, next.slot.when) > (previous.fire, previous.slot.when),
        (false, false) => {
            next.fire < previous.fire
                || next.fire == previous.fire && next.slot.when > previous.slot.when
        }
    }
}

/// Quiet times are civil times in the schedule zone, including overnight boundaries.
fn quiet(
    zone: &TimeZone,
    settings: &Reminder,
    when: Timestamp,
) -> Result<Option<Timestamp>, Error> {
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
        Err(error) => return Err(error.into()),
    };
    Ok((until > when).then_some(until))
}
