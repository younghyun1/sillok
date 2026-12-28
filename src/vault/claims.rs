//! Due slot reconciliation with a short lease and an opaque, expiring callback token.

use super::{deadlines, delivery::Alert, ledger};
use crate::error::SillokError as Error;
use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, params};
use sillok_core::{Error as Domain, client::Ref, schedule::clock::millis, task::Change};
use uuid::Uuid;

/// Never issue a stale deadline directly after wake. First coalesce the missed window.
pub(crate) fn due(
    conn: &Connection,
    account: Uuid,
    now: Timestamp,
) -> Result<Option<Alert>, Error> {
    let ms = millis(now);
    let candidate = match conn
        .query_row(
            "SELECT deadline_archive_id,deadline_item_id FROM deadline WHERE deadline_fire_ms<=?1
        ORDER BY deadline_fire_ms,deadline_archive_id,deadline_item_id LIMIT 1",
            [ms],
            |r| Ok((r.get(0), r.get(1))),
        )
        .optional()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let key = match candidate {
        Some((Ok(archive), Ok(item))) => Ref { archive, item },
        Some((Err(error), _) | (_, Err(error))) => return Err(error.into()),
        None => return Ok(None),
    };
    match deadlines::refresh(conn, key, account, now, false) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let handle = Uuid::new_v4();
    let inserted=match conn.execute("INSERT INTO delivery(delivery_handle,delivery_archive_id,delivery_item_id,delivery_revision,delivery_slot,delivery_due_ms,delivery_fire_ms,
            delivery_expires_ms,delivery_state,delivery_lease_ms,delivery_attempts)
        SELECT ?1,deadline_archive_id,deadline_item_id,deadline_revision,deadline_slot,deadline_due_ms,deadline_fire_ms,?2+86400000,'claimed',?2+30000,1
        FROM deadline WHERE deadline_archive_id=?3 AND deadline_item_id=?4 AND deadline_fire_ms<=?2",
        params![handle,ms,key.archive,key.item]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if inserted == 0 {
        return Ok(None);
    }
    match conn.execute("UPDATE delivery SET delivery_state='cancel' WHERE delivery_archive_id=?1 AND delivery_item_id=?2 AND delivery_handle<>?3
        AND delivery_state IN ('claimed','submitted','failed')",params![key.archive,key.item,handle]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match deadlines::refresh(conn, key, account, now, false) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let alert = match lookup(conn, handle, account, ms) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(Some(alert))
}

/// Incomplete submissions are recoverable after a crash. Never reissue a cancelled handle.
pub(crate) fn retry(conn: &Connection, account: Uuid, now: i64) -> Result<Option<Alert>, Error> {
    let selected=match conn.query_row("UPDATE delivery SET delivery_attempts=delivery_attempts+1,delivery_lease_ms=?1+30000,delivery_state='claimed'
        WHERE delivery_handle=(SELECT delivery_handle FROM delivery WHERE delivery_state IN ('claimed','failed') AND delivery_attempts<10
            AND delivery_lease_ms<=?1 AND delivery_expires_ms>?1 ORDER BY delivery_lease_ms LIMIT 1) RETURNING delivery_handle",
        [now],|r|r.get::<_,Uuid>(0)).optional() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let handle = match selected {
        Some(id) => id,
        None => return Ok(None),
    };
    match lookup(conn, handle, account, now) {
        Ok(value) => Ok(Some(value)),
        Err(Error::Domain(Domain::Conflict | Domain::Denied)) => {
            match conn.execute(
                "UPDATE delivery SET delivery_state='cancel' WHERE delivery_handle=?1",
                [handle],
            ) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

/// Recheck current membership, status and the shared and local switches on each dispatch.
pub(super) fn lookup(
    conn: &Connection,
    handle: Uuid,
    account: Uuid,
    now: i64,
) -> Result<Alert, Error> {
    let row=match conn.query_row("SELECT delivery_fire_ms,ledger_body,item_title FROM delivery
        JOIN archive ON archive_id=delivery_archive_id JOIN member ON member_archive_id=archive_id AND member_epoch=archive_epoch
        JOIN item ON item_archive_id=archive_id AND item_id=delivery_item_id
        JOIN preference ON preference_archive_id=archive_id AND preference_item_id=item_id AND preference_enabled=1
        JOIN ledger ON ledger_archive_id=archive_id AND ledger_id=preference_version
        JOIN schedule ON schedule_archive_id=archive_id AND schedule_revision=delivery_revision AND schedule_active=1
        WHERE delivery_handle=?1 AND delivery_state IN ('claimed','reserved','submitted') AND delivery_expires_ms>?3 AND delivery_fire_ms<=?3 AND member_account_id=?2
        AND member_role<>'viewer' AND item_reason IS NULL AND item_status<>'completed' AND (schedule_assignee IS NULL OR schedule_assignee=?2)
        AND NOT EXISTS(SELECT 1 FROM muted WHERE muted_archive_id=archive_id AND muted_item_id=item_id)",
        params![handle,account,now],|r|Ok((r.get::<_,i64>(0),r.get::<_,Vec<u8>>(1),r.get::<_,String>(2)))).optional() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (fire, data, title) = match row {
        Some((Ok(fire), Ok(data), Ok(title))) => (fire, data, title),
        Some((Err(error), _, _) | (_, Err(error), _) | (_, _, Err(error))) => {
            return Err(error.into());
        }
        None => return Err(Domain::Conflict.into()),
    };
    let event = match ledger::decode(&data) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let settings = match event.change {
        Change::Remind { settings, .. } => settings,
        _ => return Err(Domain::Reference.into()),
    };
    Ok(Alert {
        handle,
        fire,
        strong: settings.strong,
        sensitive: settings.sensitive,
        title: super::delivery::preview(&title, settings.sensitive),
        review: false,
    })
}
