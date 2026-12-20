//! A current-only grant includes the still-open collective slot and aggregate goal progress.
//! No preceding actions, historical counts or prior submitter identities are included.
use crate::{error::SillokError as Error, vault::evidence};
use jiff::{SignedDuration, Timestamp};
use rusqlite::Row;
use sillok_core::{
    Error as Domain,
    policy::Assignment,
    schedule::{calendar, expand::Window, rule::Cadence, slot::Anchor},
    task::Plan,
};
use sillok_wire::baseline::{Baseline, Pivot, Progress};
use uuid::Uuid;

/// The activation cutoff changes the preview range, never the immutable recurrence origin.
pub(super) fn include(
    state: &mut Baseline,
    row: &Row<'_>,
    revision: Uuid,
    plan: &mut Plan,
    now: Timestamp,
) -> Result<(), Error> {
    if plan.assignment == Assignment::Each {
        plan.from = plan.from.max(now);
        return Ok(());
    }
    let anchor = match pivot(state, row, revision) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if let Cadence::Goal { period, .. } = plan.rule.cadence {
        let zone = match plan.rule.validate() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let (first, last) =
            match calendar::period_bounds(zone.to_datetime(now).date(), period, &zone) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
        let amount = match progress(row, first.as_millisecond(), last.as_millisecond()) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if amount > 0 {
            state.progress.push(Progress {
                revision,
                start: first,
                amount,
            });
        }
    }
    let closed = match row.get::<_, Option<i64>>(4) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let cutoff = match boundary(plan, now, anchor, closed) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    plan.from = plan.from.max(cutoff);
    Ok(())
}

/// At most one due collective slot travels with the grant. An already closed one stays closed.
fn boundary(
    plan: &Plan,
    now: Timestamp,
    anchor: Option<Anchor>,
    closed: Option<i64>,
) -> Result<Timestamp, Error> {
    let from = match plan.rule.cadence {
        Cadence::Once | Cadence::After { .. } => plan.from,
        _ => {
            let yesterday = match now.checked_sub(SignedDuration::from_hours(24)) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            yesterday.max(plan.from)
        }
    };
    if from >= now {
        return Ok(now);
    }
    let until = match now.checked_add(SignedDuration::from_millis(1)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut slots = match plan.rule.expand(Window {
        from,
        until,
        anchor,
    }) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut latest = None;
    for _ in 0..32 {
        let page = match slots.page(512) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        for slot in page {
            if slot.eligible() && latest.is_none_or(|old| old < slot.when) {
                latest = Some(slot.when);
            }
        }
        if slots.finished() {
            return match latest {
                Some(t)
                    if closed.is_none_or(|ms| ms < t.as_millisecond())
                        || matches!(plan.rule.cadence, Cadence::Goal { .. }) =>
                {
                    Ok(t)
                }
                _ => Ok(now),
            };
        }
    }
    Err(Domain::Limit.into())
}

/// Sum only the current local period, including the prior partial grant if the owner also joined late.
fn progress(row: &Row<'_>, from: i64, until: i64) -> Result<u64, Error> {
    let earlier = match row.get::<_, Option<i64>>(6) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut total = 0u64;
    if earlier == Some(from) {
        let previous = match row.get::<_, i64>(7) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        total = previous as u64;
    }
    let raw = match row.get::<_, String>(5) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if raw.len() > 131072 {
        return Err(Domain::Limit.into());
    }
    let amounts = match serde_json::from_str::<Vec<(i64, u64)>>(&raw) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    for (at, amount) in amounts {
        if at >= from && at < until {
            total = total.saturating_add(amount);
        }
    }
    Ok(total)
}

/// Carry the sole active anchor of a completion-relative rule.
fn pivot(state: &mut Baseline, row: &Row<'_>, revision: Uuid) -> Result<Option<Anchor>, Error> {
    let raw: Option<Vec<u8>> = match row.get(1) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let anchor = match raw {
        Some(bytes) => {
            let action = match evidence::action(&bytes) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let depth = match row.get(2) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            action.anchor(depth)
        }
        None => {
            let raw: Option<Vec<u8>> = match row.get(3) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let value = match raw.as_deref().map(serde_json::from_slice).transpose() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            value
        }
    };
    if let Some(anchor) = anchor {
        state.pivots.push(Pivot { revision, anchor });
    }
    Ok(anchor)
}
