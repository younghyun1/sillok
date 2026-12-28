//! Rolling mobile schedules use the desktop occurrence planner and transactionally reserved handles.

use super::{
    candidates::Alarm,
    deadlines,
    delivery::Alert,
    ledger,
    profile::Vault,
    reservation::{self, Pending},
};
use crate::error::SillokError as Error;
use jiff::{SignedDuration, Timestamp};
use rusqlite::{Connection, params};
use sillok_core::{client::Ref, schedule::clock::millis, task::Change};
use std::collections::BTreeMap;
use uuid::Uuid;

/// A whole bounded registration diff. Private titles, series keys and account IDs stay in the vault.
pub struct Horizon {
    pub upcoming: Vec<Alert>,
    pub cancel: Vec<Uuid>,
    pub limited: bool,
}

impl Vault {
    /// Reserve up to 48 notifications, leaving room for system and near-term changes.
    pub fn horizon(&mut self, now: Timestamp, limit: u8) -> Result<Horizon, Error> {
        if limit > 48 {
            return Err(sillok_core::Error::Limit.into());
        }
        let tx = match self.conn.transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match advance(&tx, self.account, now) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let count = usize::from(limit);
        let mut candidates = match first(&tx, limit + 1) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut selected = Vec::with_capacity(count);
        while selected.len() < count {
            let Some(((_, key), entry)) = candidates.pop_first() else {
                break;
            };
            let after = match entry.alarm.fire.checked_add(SignedDuration::from_millis(1)) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let following = match deadlines::first(&tx, key, self.account, now, Some(after)) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if let Some(alarm) = following {
                if alarm.fire < after {
                    return Err(sillok_core::Error::Conflict.into());
                }
                candidates.insert(
                    (millis(alarm.fire), key),
                    Pending {
                        alarm,
                        ..entry.clone()
                    },
                );
            }
            selected.push((key, entry));
        }
        let upcoming = match reservation::stage(&tx, now, selected) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let rows = match self.cancellations() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let cancel = rows.into_iter().map(|v| v.handle).collect();
        Ok(Horizon {
            upcoming,
            cancel,
            limited: !candidates.is_empty(),
        })
    }

    /// Native scheduling is outside the writer. Only successful OS operations are acknowledged here.
    pub fn scheduled(&mut self, accepted: &[Uuid], removed: &[Uuid]) -> Result<(), Error> {
        let tx = match self.conn.transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match reservation::confirm(&tx, accepted, removed) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }
}

type Queue = BTreeMap<(i64, Ref), Pending>;

/// Load exactly one indexed first occurrence per contender and decode only the relevant preferences.
fn first(conn: &Connection, limit: u8) -> Result<Queue, Error> {
    let mut stmt=match conn.prepare_cached("SELECT deadline_archive_id,deadline_item_id,deadline_revision,deadline_slot,deadline_fire_ms,ledger_body,item_title
        FROM deadline JOIN item ON item_archive_id=deadline_archive_id AND item_id=deadline_item_id JOIN preference ON preference_archive_id=deadline_archive_id AND preference_item_id=deadline_item_id
        JOIN ledger ON ledger_archive_id=preference_archive_id AND ledger_id=preference_version
        WHERE preference_enabled=1 ORDER BY deadline_fire_ms,deadline_archive_id,deadline_item_id LIMIT ?1") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let rows = match stmt.query_map([limit], |row| {
        <(Uuid, Uuid, Uuid, Vec<u8>, i64, Vec<u8>, String)>::try_from(row)
    }) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut queue = Queue::new();
    for row in rows {
        let (archive, item, revision, body, ms, raw, title) = match row {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let event = match ledger::decode(&raw) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Change::Remind { settings, .. } = event.change else {
            return Err(sillok_core::Error::Reference.into());
        };
        let slot = match serde_json::from_slice(&body) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let fire = match Timestamp::from_millisecond(ms) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let alarm = Alarm {
            slot,
            revision,
            fire,
        };
        queue.insert(
            (ms, Ref { archive, item }),
            Pending {
                alarm,
                strong: settings.strong,
                sensitive: settings.sensitive,
                title: super::delivery::preview(&title, settings.sensitive),
            },
        );
    }
    Ok(queue)
}

/// Only registered requests that have reached their fire time suppress another alert for that slot.
fn advance(conn: &Connection, account: Uuid, now: Timestamp) -> Result<(), Error> {
    let ms = millis(now);
    match conn.execute(
        "UPDATE delivery SET delivery_state='cancel' WHERE delivery_expires_ms<=?1
        AND delivery_state IN ('reserved','submitted')",
        [ms],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute(
        "UPDATE delivery SET delivery_state='submitted' WHERE delivery_state='reserved'
        AND delivery_platform_id='mobile' AND delivery_fire_ms<=?1",
        [ms],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute("UPDATE delivery SET delivery_state='cancel' WHERE delivery_state='submitted'
        AND delivery_platform_id='mobile' AND EXISTS(SELECT 1 FROM delivery newer
        WHERE newer.delivery_archive_id=delivery.delivery_archive_id AND newer.delivery_item_id=delivery.delivery_item_id
        AND newer.delivery_fire_ms>delivery.delivery_fire_ms AND newer.delivery_fire_ms<=?1
        AND newer.delivery_state IN ('submitted','acted','dismissed'))",[ms]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute("DELETE FROM delivery WHERE delivery_handle IN(SELECT delivery_handle FROM delivery WHERE delivery_expires_ms<?1
        AND delivery_state IN ('acted','dismissed','withdrawn') ORDER BY delivery_expires_ms LIMIT 256)",params![ms.saturating_sub(604_800_000)]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let mut stmt = match conn.prepare_cached(
        "SELECT deadline_archive_id,deadline_item_id FROM deadline WHERE deadline_fire_ms<=?1
        ORDER BY deadline_fire_ms,deadline_archive_id,deadline_item_id LIMIT 96",
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let rows = match stmt.query_map([ms], |r| <(Uuid, Uuid)>::try_from(r)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let due = match rows.collect::<rusqlite::Result<Vec<_>>>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    drop(stmt);
    for (archive, item) in due {
        match deadlines::refresh(conn, Ref { archive, item }, account, now, false) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}
