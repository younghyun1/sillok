//! Withdraw unpublished shared edits atomically with a membership change.
//! The local journal retains every proposal. No later snapshot includes it.
use crate::{
    error::SillokError as Error,
    vault::{
        archive,
        commit::{self, Session},
        ledger,
    },
};
use rusqlite::{Connection, OptionalExtension, params};
use sillok_core::{Error as Domain, policy::Role};
use uuid::Uuid;

/// Keep opaque cancellation handles independent of the live projections.
pub(in crate::vault) fn install(conn: &Connection) -> Result<(), Error> {
    match conn.execute_batch(include_str!("../../../migrations/vault/0004/isolation.sql")) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    crate::vault::search_index::install(conn)
}

/// Writes follow ledger order. Once an unpublished operation is refused, a
/// later edit may have read any of its fields, including parent and tag IDs.
pub(super) fn suffix(conn: &Connection, id: Uuid, now: i64) -> Result<(), Error> {
    match conn.execute("INSERT OR IGNORE INTO isolated SELECT ?1,outbox_operation,'depends_on_unsent',?2 FROM outbox
        WHERE outbox_archive_id=?1 AND outbox_kind='service' AND outbox_sequence>=(
            SELECT min(o.outbox_sequence) FROM outbox o JOIN isolated ON isolated_archive_id=o.outbox_archive_id
            AND isolated_operation_id=o.outbox_operation WHERE o.outbox_archive_id=?1 AND o.outbox_kind='service')",
        params![id,now]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    review(conn, id)
}

/// Open a private review only for the affected local operations. The outbox
/// is still present at this point, so old acknowledgements stay closed.
pub(super) fn review(conn: &Connection, id: Uuid) -> Result<(), Error> {
    match conn.execute("UPDATE ledger SET ledger_conflict=1 WHERE ledger_archive_id=?1 AND ledger_local=1
        AND ledger_body IS NOT NULL AND ledger_id IN (SELECT isolated_operation_id FROM isolated JOIN outbox
        ON isolated_archive_id=outbox_archive_id AND isolated_operation_id=outbox_operation WHERE isolated_archive_id=?1)
        AND EXISTS(SELECT 1 FROM archive WHERE archive_id=?1 AND archive_kind='shared')",[id]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// This path is exclusive to shared archives. Private Work and Git may
/// have an independently committed history at another destination.
pub(super) fn rebuild(conn: &Connection, id: Uuid, session: Session) -> Result<(), Error> {
    if conn.is_autocommit() || session.local || id == session.work {
        return Err(Domain::Denied.into());
    }
    let shared = match conn.query_row(
        "SELECT archive_kind='shared' FROM archive WHERE archive_id=?1",
        [id],
        |r| r.get::<_, bool>(0),
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !shared {
        return Err(Domain::Denied.into());
    }
    // Store the scratch pages in the encrypted main database. Rows disappear
    // on rollback, and large histories do not require an in-memory copy.
    match conn.execute(
        "CREATE TABLE retained_mute AS SELECT * FROM muted WHERE muted_archive_id=?1",
        [id],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute(
        "CREATE TABLE retained_alert AS SELECT * FROM delivery WHERE delivery_archive_id=?1
        AND delivery_fire_ms<=?2 AND delivery_state<>'reserved'",
        params![id, session.now.as_millisecond()],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute("CREATE TABLE retained_ack AS SELECT ledger_sequence FROM ledger LEFT JOIN review
        ON review_sequence=ledger_sequence WHERE ledger_archive_id=?1 AND ledger_conflict=1 AND review_sequence IS NULL",[id]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute("DELETE FROM outcome WHERE outcome_archive_id=?1", [id]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute("DELETE FROM item WHERE item_archive_id=?1", [id]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute("DELETE FROM category WHERE category_archive_id=?1", [id]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute(
        "DELETE FROM saved_view WHERE saved_view_archive_id=?1",
        [id],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute("DELETE FROM lineage WHERE lineage_archive_id=?1", [id]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute("UPDATE ledger SET ledger_conflict=0 WHERE ledger_archive_id=?1 AND ledger_conflict=1 AND NOT EXISTS(
        SELECT 1 FROM isolated WHERE isolated_archive_id=?1 AND isolated_operation_id=ledger_id)",[id]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match replay(conn, id, session) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    // Retain the deduplication floor but invalidate every old callback.
    // Mobile regenerates future reservations with new opaque handles.
    let restore="INSERT INTO muted SELECT * FROM retained_mute WHERE EXISTS(
            SELECT 1 FROM item WHERE item_archive_id=muted_archive_id AND item_id=muted_item_id);
        UPDATE retained_alert SET delivery_state='withdrawn',delivery_lease_ms=NULL,delivery_platform_id=NULL;
        INSERT INTO delivery SELECT * FROM retained_alert WHERE EXISTS(
            SELECT 1 FROM schedule WHERE schedule_archive_id=delivery_archive_id AND schedule_revision=delivery_revision);
        DELETE FROM review WHERE review_sequence IN (SELECT ledger_sequence FROM retained_ack);
        DROP TABLE retained_mute;
        DROP TABLE retained_alert;
        DROP TABLE retained_ack;";
    match conn.execute_batch(restore) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute("DELETE FROM deadline WHERE deadline_archive_id=?1", [id]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    super::withdraw::enable(conn, id, session.account, session.now)
}

/// Page by sequence so that rewriting a conflict bit cannot disturb the
/// scan. Read each sealed change with the rights at its signing epoch.
/// An unsigned baseline is already authenticated as a whole by the owner.
fn replay(conn: &Connection, id: Uuid, mut session: Session) -> Result<(), Error> {
    let mut read=match conn.prepare("SELECT ledger_sequence,ledger_body,ledger_local,sealed_epoch,member_role
        FROM ledger LEFT JOIN sealed ON sealed_archive_id=?1 AND sealed_operation=ledger_id
        LEFT JOIN member ON member_archive_id=?1 AND member_epoch=sealed_epoch AND member_account_id=ledger_author_id
        WHERE ledger_archive_id=?1 AND ledger_body IS NOT NULL AND ledger_sequence>?2 AND NOT EXISTS(
            SELECT 1 FROM isolated WHERE isolated_archive_id=?1 AND isolated_operation_id=ledger_id)
        ORDER BY ledger_sequence LIMIT 1") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut after = 0i64;
    loop {
        let row = match read
            .query_row(params![id, after], |r| {
                <(i64, Vec<u8>, bool, Option<i64>, Option<String>)>::try_from(r)
            })
            .optional()
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let Some((seq, raw, local, epoch, label)) = row else {
            return Ok(());
        };
        after = seq;
        let event = match ledger::decode(&raw) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        drop(raw);
        let role = match (label, epoch) {
            (Some(value), Some(_)) => match archive::parse_role(&value) {
                Ok(value) => value,
                Err(error) => return Err(error),
            },
            (None, None) if !local => Role::Owner,
            (None, None) if event.author == session.account => {
                let (_, role) = match archive::access(conn, id, session.account) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                role
            }
            _ => return Err(Domain::Denied.into()),
        };
        if event.archive != id || !role.allows(event.change.class()) {
            return Err(Domain::Denied.into());
        }
        session.epoch = epoch;
        match commit::project_stored(conn, &event, session, role) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
}
