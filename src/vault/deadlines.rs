//! One indexed local deadline per routine. No materialized future event stream.

use super::{
    candidates::{self, Alarm},
    ledger,
};
use crate::error::SillokError as Error;
use jiff::{SignedDuration, Timestamp};
use rusqlite::{Connection, params};
use sillok_core::{Error as Domain, client::Ref, schedule::clock::millis, task::Change};
use uuid::Uuid;

/// Cancel all alerts only for a rule, mute, closure or preference change.
pub(crate) fn refresh(
    conn: &Connection,
    key: Ref,
    account: Uuid,
    now: Timestamp,
    withdraw: bool,
) -> Result<(), Error> {
    if withdraw {
        match conn.execute("UPDATE delivery SET delivery_state='cancel' WHERE delivery_archive_id=?1 AND delivery_item_id=?2
            AND delivery_state IN ('reserved','claimed','submitted','failed')",params![key.archive,key.item]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    match conn.execute(
        "DELETE FROM deadline WHERE deadline_archive_id=?1 AND deadline_item_id=?2",
        params![key.archive, key.item],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let next = match first(conn, key, account, now, None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if let Some(alarm) = next {
        let encoded = match serde_json::to_vec(&alarm.slot) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match conn.execute(
            "INSERT INTO deadline VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![
                key.archive,
                key.item,
                alarm.revision,
                millis(alarm.slot.when),
                millis(alarm.fire),
                encoded,
                sillok_core::TZDB
            ],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// Seek by effective boundary. A later version can be scheduled in advance.
pub(crate) fn first(
    conn: &Connection,
    key: Ref,
    account: Uuid,
    now: Timestamp,
    after: Option<Timestamp>,
) -> Result<Option<Alarm>, Error> {
    let yesterday = match now.checked_sub(SignedDuration::from_hours(24)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut stmt=match conn.prepare_cached("WITH versions AS (
         SELECT schedule_revision,schedule_enabled,schedule_assignee,schedule_frequency,
          lead(schedule_boundary_ms) OVER (ORDER BY schedule_boundary_ms) AS last
         FROM schedule WHERE schedule_archive_id=?1 AND schedule_item_id=?2 AND schedule_active=1)
         SELECT schedule_revision,r.ledger_body,p.ledger_body,last,
         (SELECT max(delivery_fire_ms) FROM delivery WHERE delivery_archive_id=?1 AND delivery_item_id=?2 AND delivery_revision=schedule_revision
             AND delivery_fire_ms<=?5 AND delivery_state IN ('submitted','claimed','failed','dismissed','acted','withdrawn','cancel')),member_eligible_ms
         FROM versions JOIN item ON item_archive_id=?1 AND item_id=?2
         JOIN archive ON archive_id=item_archive_id JOIN member ON member_archive_id=archive_id AND member_epoch=archive_epoch AND member_account_id=?3
         JOIN ledger r ON r.ledger_archive_id=?1 AND r.ledger_id=schedule_revision
         JOIN preference ON preference_archive_id=?1 AND preference_item_id=?2
         JOIN ledger p ON p.ledger_archive_id=?1 AND p.ledger_id=preference_version
         WHERE preference_enabled=1 AND item_reason IS NULL AND item_status<>'completed' AND member_role<>'viewer'
           AND schedule_enabled=1 AND (schedule_assignee IS NULL OR schedule_assignee=?3)
           AND (last IS NULL OR last>?4)
           AND NOT EXISTS (SELECT 1 FROM muted WHERE muted_archive_id=?1 AND muted_item_id=?2)
         ORDER BY last NULLS LAST LIMIT 65") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match stmt.query(params![
        key.archive,
        key.item,
        account,
        millis(yesterday),
        millis(now)
    ]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    for _ in 0..64 {
        let next = match rows.next() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let r = match next {
            Some(value) => value,
            None => return Ok(None),
        };
        let revision = match r.get(0) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let bytes: Vec<u8> = match r.get(1) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let event = match ledger::decode(&bytes) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut plan = match event.change {
            Change::Schedule {
                plan: Some(value), ..
            } => value,
            _ => return Err(Domain::Reference.into()),
        };
        let eligible = match r.get(5) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let active = match super::responsibility::project(&mut plan, eligible) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if !active || !plan.rule.has_alert_times() {
            continue;
        }
        let bytes: Vec<u8> = match r.get(2) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let event = match ledger::decode(&bytes) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let reminder = match event.change {
            Change::Remind { settings, .. } => settings,
            _ => return Err(Domain::Reference.into()),
        };
        let last: Option<i64> = match r.get(3) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let previous: Option<i64> = match r.get(4) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let until = match last {
            Some(ms) => {
                let value = match Timestamp::from_millisecond(ms) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                value
            }
            None => Timestamp::MAX,
        };
        let since = match previous {
            Some(ms) => {
                let first = match Timestamp::from_millisecond(ms.saturating_add(1)) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                first.max(yesterday)
            }
            None => yesterday,
        };
        let since = match after {
            Some(t) => since.max(t),
            None => since,
        };
        let window = candidates::Search {
            now,
            until,
            since: since.max(plan.from),
            account,
            key,
            revision,
        };
        let value = match window.choose(conn, &plan, &reminder) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if value.is_some() {
            return Ok(value);
        }
    }
    Err(Domain::Limit.into())
}
