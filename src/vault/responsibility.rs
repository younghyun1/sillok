//! Per-account responsibility begins at signed admission, even when older archive keys were granted.
use crate::error::SillokError as Error;
use jiff::Timestamp;
use rusqlite::{Connection, params};
use sillok_core::{
    Error as Domain,
    policy::Assignment,
    schedule::{clock::resolve, rule::Cadence},
    task::Plan,
};
use uuid::Uuid;

/// Restrict this decoded projection only. Persisted rules remain identical across members.
/// A newly eligible member starts their own completion-relative chain at the next local start time.
pub(super) fn project(plan: &mut Plan, eligible_ms: i64) -> Result<bool, Error> {
    if plan.assignment != Assignment::Each {
        return Ok(true);
    }
    let eligible = match Timestamp::from_millisecond(eligible_ms) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    plan.from = plan.from.max(eligible);
    if !matches!(plan.rule.cadence, Cadence::After { .. }) {
        return Ok(true);
    }
    let zone = match plan.rule.validate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (initial, _) = match resolve(&zone, plan.rule.start) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if initial >= eligible {
        return Ok(true);
    }
    let day = zone.to_datetime(eligible).date();
    let time = plan.rule.start.time();
    let mut start = day.to_datetime(time);
    let (when, _) = match resolve(&zone, start) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if when < eligible {
        let next = match day.tomorrow() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        start = next.to_datetime(time);
    }
    if plan.rule.through.is_some_and(|last| last < start.date()) {
        return Ok(false);
    }
    plan.rule.start = start;
    Ok(true)
}

/// Retain the epoch of the accepted operation. A later departure cannot invalidate a prior action.
pub(super) fn authorize(
    conn: &Connection,
    plan: &mut Plan,
    archive: Uuid,
    actor: Uuid,
    epoch: Option<i64>,
    when: Timestamp,
) -> Result<(), Error> {
    if plan.assignment != Assignment::Each {
        return Ok(());
    }
    let eligible=match conn.query_row("SELECT member_eligible_ms FROM member JOIN archive ON archive_id=member_archive_id
        WHERE member_archive_id=?1 AND member_account_id=?2 AND member_epoch=coalesce(?3,archive_epoch)
        AND member_role<>'viewer'",params![archive,actor,epoch],|r|r.get::<_,i64>(0)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let active = match project(plan, eligible) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if !active || when < plan.from {
        return Err(Domain::Denied.into());
    }
    Ok(())
}

/// When the issuer of a schedule names an assignee, check the membership in force at submission.
/// A snapshot can retain an assignment whose former member has left the list. It remains inert.
pub(super) fn assignee(
    conn: &Connection,
    archive: Uuid,
    epoch: Option<i64>,
    account: Uuid,
) -> Result<(), Error> {
    let allowed=match conn.query_row("SELECT EXISTS(SELECT 1 FROM member JOIN archive ON archive_id=member_archive_id
        WHERE member_archive_id=?1 AND member_account_id=?2 AND member_epoch=coalesce(?3,archive_epoch)
        AND member_role<>'viewer')",params![archive,account,epoch],|r|r.get::<_,bool>(0)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if allowed {
        Ok(())
    } else {
        Err(Domain::Denied.into())
    }
}
