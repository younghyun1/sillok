//! Resolve the next eligible time from the actual rule, regardless of which alerts the OS accepted.
use super::{archive, plans, profile::Vault};
use crate::error::SillokError as Error;
use jiff::{SignedDuration, Timestamp};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use sillok_core::{
    Error as Domain, action,
    client::{Occasion, Ref},
    policy::Class,
    schedule::{
        expand::{PAGE, Window},
        rule::{Cadence, Rule},
    },
};

/// A preview is advisory. Commits revalidate against current time and signed schedule revision.
#[derive(Debug, Copy, Clone, Serialize, Deserialize)]
pub struct Bounds {
    pub after: Timestamp,
    pub through: Timestamp,
    pub constrained: bool,
}

impl Bounds {
    pub fn preset(self, minutes: u16) -> Result<Timestamp, Error> {
        let until = match action::snooze(self.after, minutes, Some(self.through)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(until)
    }

    pub fn accepts(self, at: Timestamp) -> bool {
        at > self.after && at <= self.through
    }
}

impl Vault {
    /// Inspect one slot only. A later replacement can shorten the range even if the older rule repeats.
    pub fn snooze_bounds(&self, at: &Occasion, now: Timestamp) -> Result<Bounds, Error> {
        let key = Ref {
            archive: at.key.archive,
            item: at.key.series,
        };
        let (_, role) = match archive::access(&self.conn, key.archive, self.account) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if !at.open() || !role.allows(Class::Outcome) {
            return Err(Domain::Denied.into());
        }
        let plan = match plans::revision(&self.conn, key, at.key.revision, at.slot.when) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let member = match plan.assignment.member(self.account) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if member != at.key.member || !plan.rule.has_alert_times() {
            return Err(Domain::Denied.into());
        }
        bounds(&self.conn, &plan.rule, key, at.slot.when, now)
    }
}

pub(super) fn bounds(
    conn: &Connection,
    rule: &Rule,
    key: Ref,
    due: Timestamp,
    now: Timestamp,
) -> Result<Bounds, Error> {
    let after = now.max(due);
    let week = match now.checked_add(SignedDuration::from_hours(168)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if after >= week || due.duration_until(now) > SignedDuration::from_hours(168) {
        return Err(Domain::Conflict.into());
    }
    let boundary = match conn.query_row(
        "SELECT min(schedule_boundary_ms) FROM schedule WHERE schedule_archive_id=?1
        AND schedule_item_id=?2 AND schedule_active=1 AND schedule_boundary_ms>?3",
        params![key.archive, key.item, due.as_millisecond()],
        |r| r.get::<_, Option<i64>>(0),
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut through = match boundary {
        Some(ms) => {
            let next = match Timestamp::from_millisecond(ms) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            week.min(next)
        }
        None => week,
    };
    if through <= after {
        return Err(Domain::Conflict.into());
    }
    if !matches!(rule.cadence, Cadence::After { .. }) {
        let from = match due.checked_add(SignedDuration::from_nanos(1)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if from < through {
            through = match following(rule, from, through) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
        }
    }
    if through <= after {
        return Err(Domain::Conflict.into());
    }
    Ok(Bounds {
        after,
        through,
        constrained: through < week,
    })
}

/// A moved occurrence can be emitted out of time order. Scan bounded pages only if a move exists.
fn following(rule: &Rule, from: Timestamp, until: Timestamp) -> Result<Timestamp, Error> {
    let mut cursor = match rule.expand(Window {
        from,
        until,
        anchor: None,
    }) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let ordered = !rule.exceptions.iter().any(|entry| entry.moved_to.is_some());
    let mut first = until;
    for _ in 0..64 {
        let rows = match cursor.page(if ordered && rule.pauses.is_empty() {
            16
        } else {
            PAGE
        }) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        for slot in rows {
            if slot.eligible() {
                first = first.min(slot.when);
            }
        }
        if cursor.finished() || (ordered && first < until) {
            return Ok(first);
        }
    }
    Err(Domain::Limit.into())
}
