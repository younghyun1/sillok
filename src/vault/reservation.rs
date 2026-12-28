//! Reserve a bounded, stable set of device-local callback handles in one transaction.

use super::{candidates::Alarm, delivery::Alert};
use crate::error::SillokError as Error;
use jiff::Timestamp;
use rusqlite::{Connection, params, params_from_iter};
use sillok_core::{client::Ref, schedule::clock::millis};
use uuid::Uuid;

/// Future OS requests are distinct from notifications that have already been displayed.
struct Existing {
    key: Ref,
    revision: Uuid,
    slot: Vec<u8>,
    fire: i64,
    handle: Uuid,
}

#[derive(Clone)]
pub(super) struct Pending {
    pub alarm: Alarm,
    pub strong: bool,
    pub sensitive: bool,
    pub title: Option<std::sync::Arc<str>>,
}

/// No-op refreshes preserve handles, including when a second app instance resumes after OS scheduling.
pub(super) fn stage(
    conn: &Connection,
    now: Timestamp,
    desired: Vec<(Ref, Pending)>,
) -> Result<Vec<Alert>, Error> {
    let mut existing = match read(conn) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut alerts = Vec::with_capacity(desired.len());
    let mut add=match conn.prepare_cached("INSERT INTO delivery(delivery_handle,delivery_archive_id,delivery_item_id,delivery_revision,
        delivery_slot,delivery_due_ms,delivery_fire_ms,delivery_expires_ms,delivery_state,delivery_attempts)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,'reserved',1)") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    for (key, request) in desired {
        let alarm = request.alarm;
        let fire = millis(alarm.fire);
        let bytes = match serde_json::to_vec(&alarm.slot) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let index = existing.iter().position(|v| {
            v.key == key && v.revision == alarm.revision && v.fire == fire && v.slot == bytes
        });
        let handle = match index {
            Some(i) => existing.swap_remove(i).handle,
            None => {
                let id = Uuid::new_v4();
                let expires = fire.max(millis(now)).saturating_add(86_400_000);
                match add.execute(params![
                    id,
                    key.archive,
                    key.item,
                    alarm.revision,
                    bytes,
                    millis(alarm.slot.when),
                    fire,
                    expires
                ]) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                id
            }
        };
        alerts.push(Alert {
            review: false,
            handle,
            fire,
            strong: request.strong,
            sensitive: request.sensitive,
            title: request.title,
        });
    }
    drop(add);
    if !existing.is_empty() {
        let marks = marks(existing.len());
        match conn.execute(&format!("UPDATE delivery SET delivery_state='cancel' WHERE delivery_handle IN ({marks}) AND delivery_state='reserved'"),
            params_from_iter(existing.iter().map(|value|value.handle))) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(alerts)
}

/// Reuse one indexed scan rather than querying existence per alarm.
fn read(conn: &Connection) -> Result<Vec<Existing>, Error> {
    let mut stmt=match conn.prepare_cached("SELECT delivery_archive_id,delivery_item_id,delivery_revision,delivery_slot,delivery_fire_ms,delivery_handle
        FROM delivery WHERE delivery_state='reserved' LIMIT 65") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let rows = match stmt.query_map([], |row| {
        <(Uuid, Uuid, Uuid, Vec<u8>, i64, Uuid)>::try_from(row)
    }) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut all = Vec::with_capacity(48);
    for row in rows {
        let (archive, item, revision, slot, fire, handle) = match row {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        all.push(Existing {
            key: Ref { archive, item },
            revision,
            slot,
            fire,
            handle,
        });
    }
    if all.len() > 64 {
        return Err(sillok_core::Error::Limit.into());
    }
    Ok(all)
}

fn marks(count: usize) -> String {
    std::iter::repeat_n("?", count)
        .collect::<Vec<_>>()
        .join(",")
}

/// An OS acknowledgement may race with a remote cancellation. Never resurrect cancelled rows.
pub(super) fn confirm(conn: &Connection, accepted: &[Uuid], removed: &[Uuid]) -> Result<(), Error> {
    if accepted.len() > 64 || removed.len() > 64 {
        return Err(sillok_core::Error::Limit.into());
    }
    if !accepted.is_empty() {
        let ids = marks(accepted.len());
        match conn.execute(
            &format!(
                "UPDATE delivery SET delivery_platform_id='mobile' WHERE delivery_state='reserved'
            AND delivery_handle IN ({ids})"
            ),
            params_from_iter(accepted),
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    if !removed.is_empty() {
        let ids = marks(removed.len());
        match conn.execute(
            &format!("DELETE FROM retired_alert WHERE retired_alert_handle IN ({ids})"),
            params_from_iter(removed),
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match conn.execute(&format!("UPDATE delivery SET delivery_state='withdrawn',delivery_platform_id=NULL WHERE delivery_state='cancel'
            AND delivery_handle IN ({ids})"),params_from_iter(removed)) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}
