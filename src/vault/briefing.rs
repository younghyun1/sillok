//! Group late desktop alerts using a presentation-only handle. Keep the
//! individual expiring handles so an action never applies to multiple items.
use super::delivery::Alert;
use crate::error::SillokError as Error;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use uuid::Uuid;

/// For an earlier development build the upgrade is both local and additive.
pub(super) fn upgrade(conn: &mut Connection) -> Result<(), Error> {
    let tx = match conn.transaction_with_behavior(TransactionBehavior::Immediate) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match install(&tx) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match tx.commit() {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Create the cancellation triggers before any native consumer can run.
pub(super) fn install(conn: &Connection) -> Result<(), Error> {
    match conn.execute_batch(include_str!("../../migrations/vault/0004/briefing.sql")) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    super::work_replay::install(conn)
}

/// A single late reminder still has its buttons. After a group starts, drain
/// through the same cutoff in bounded transactions without swallowing on-time alerts.
pub(super) fn group(conn: &Connection, alert: Alert, now: i64) -> Result<Option<Alert>, Error> {
    let cutoff = now.saturating_sub(60_000);
    if alert.fire > cutoff {
        return Ok(Some(alert));
    }
    let existing=match conn.query_row("SELECT briefing_id FROM briefing WHERE briefing_cancel=0
        AND briefing_through_ms BETWEEN max(?1,?2-300000) AND ?2 ORDER BY briefing_through_ms DESC LIMIT 1",
        params![alert.fire,cutoff],|r|r.get::<_,Uuid>(0)).optional() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let handle = match existing {
        Some(id) => id,
        None => {
            let more=match conn.query_row("SELECT EXISTS(SELECT 1 FROM deadline WHERE deadline_fire_ms<=?1)
                OR EXISTS(SELECT 1 FROM delivery WHERE delivery_state IN ('claimed','failed') AND delivery_attempts<10
                AND delivery_lease_ms<=?2 AND delivery_fire_ms<=?1 AND delivery_expires_ms>?2)",params![cutoff,now],|r|r.get::<_,bool>(0)) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if !more {
                return Ok(Some(alert));
            }
            let id = Uuid::new_v4();
            match conn.execute("INSERT INTO briefing(briefing_id,briefing_through_ms,briefing_lease_ms,briefing_attempts) VALUES(?1,?2,?3+30000,1)",params![id,cutoff,now]) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            id
        }
    };
    match conn.execute("UPDATE delivery SET delivery_state='submitted',delivery_platform_id='review',delivery_lease_ms=NULL
        WHERE delivery_handle=?1 AND delivery_state='claimed'",[alert.handle]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute(
        "INSERT INTO briefing_entry VALUES(?1,?2)",
        params![alert.handle, handle],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(existing.is_none().then_some(notice(handle, cutoff)))
}

/// Recover lost acknowledgements and apply the normal attempt limit.
pub(super) fn retry(conn: &Connection, now: i64) -> Result<Option<Alert>, Error> {
    let selected=match conn.query_row("UPDATE briefing SET briefing_attempts=briefing_attempts+1,briefing_lease_ms=?1+30000
        WHERE briefing_id=(SELECT briefing_id FROM briefing WHERE briefing_cancel=0 AND briefing_attempts<10
        AND briefing_lease_ms<=?1 ORDER BY briefing_lease_ms LIMIT 1) RETURNING briefing_id,briefing_through_ms",
        [now],|r|<(Uuid,i64)>::try_from(r)).optional() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(selected.map(|(id, fire)| notice(id, fire)))
}

/// The group has neither a title nor a strong alarm. Its UUID is never a valid click.
fn notice(handle: Uuid, fire: i64) -> Alert {
    Alert {
        handle,
        fire,
        sensitive: true,
        title: None,
        strong: false,
        review: true,
    }
}

/// Late OS acknowledgements for an obsolete group must trigger withdrawal.
pub(super) fn submitted(
    conn: &Connection,
    id: Uuid,
    platform: Option<&str>,
    now: i64,
) -> Result<bool, Error> {
    let updated = match conn.execute(
        "UPDATE briefing SET briefing_platform_id=?2,
        briefing_lease_ms=CASE WHEN ?2 IS NULL THEN ?3+min(900000,1000*(1<<briefing_attempts)) END
        WHERE briefing_id=?1 AND briefing_cancel=0 AND briefing_lease_ms IS NOT NULL",
        params![id, platform, now],
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(updated == 1)
}
