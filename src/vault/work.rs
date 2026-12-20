//! Index canonical CLI events in Work without copying the archive or losing desktop metadata.

use super::{commit::Session, ledger, plans};
use crate::{domain::event::envelope::Event, error::SillokError as Error};
use rusqlite::{Connection, OptionalExtension, params};
use sillok_core::{Error as Domain, client::Ref, task::Event as ChangeEvent};
use uuid::Uuid;

pub(crate) use super::mirror::mirror;

/// Update the durable log reference, normalized Work fields, reminders and outbox in one transaction.
pub(crate) fn track(
    conn: &Connection,
    event: &Event,
    archive: Uuid,
    account: Uuid,
    local: bool,
) -> Result<(), Error> {
    let id = Uuid::from_bytes(event.id().as_bytes());
    let item = event
        .body
        .kind
        .record_id()
        .map(|value| Uuid::from_bytes(value.as_bytes()));
    let instant = event.body.recorded_at;
    match conn.execute("INSERT INTO ledger(ledger_archive_id,ledger_id,ledger_item_id,ledger_author_id,ledger_recorded_ms,ledger_legacy_id,ledger_priority,ledger_local,ledger_activity_ms,ledger_label)
        VALUES(?1,?2,?3,?4,?5,?2,0,?6,?7,?8)",params![archive,id,item,account,instant.as_millis(),local,event.body.event_at.as_millis(),event.body.kind.label()]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let now = jiff::Timestamp::now();
    if let Some(item) = item {
        let key = Ref { archive, item };
        match index(conn, key) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if !local && event.body.kind.created_kind().is_some() {
            match super::work_fields::decorate(conn, key, None) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        match plans::refresh(conn, key, account, now, true) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    ledger::finish(conn, archive, id, item, now, local)
}

/// Preserve task decorations, date, category memberships and immutable creation context.
pub(crate) fn index(conn: &Connection, key: Ref) -> Result<(), Error> {
    let version = match super::work_fields::latest(conn, key) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match conn.execute("INSERT INTO item(item_archive_id,item_id,item_version,item_kind,item_title,item_purpose,item_note,item_status,item_reason,item_parent_id,item_created_ms,item_updated_ms,item_repository)
        SELECT ?1,record_id,?3,record_kind,record_text,record_purpose,record_note,coalesce(record_prior_status,record_status),
        record_retraction_reason,record_parent_record_id,record_created_at_ms,record_updated_at_ms,coalesce(work_context_git_root,work_context_cwd)
        FROM record JOIN work_context ON record_work_context_id=work_context_id WHERE record_id=?2
        ON CONFLICT(item_archive_id,item_id) DO UPDATE SET
        item_kind=excluded.item_kind,item_repository=excluded.item_repository,item_created_ms=excluded.item_created_ms,
        item_version=excluded.item_version,item_title=excluded.item_title,item_purpose=excluded.item_purpose,item_note=excluded.item_note,
        item_status=excluded.item_status,item_reason=excluded.item_reason,item_parent_id=excluded.item_parent_id,item_updated_ms=excluded.item_updated_ms",
        params![key.archive,key.item,version]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute(
        "DELETE FROM item_tag WHERE item_tag_archive_id=?1 AND item_tag_item_id=?2",
        params![key.archive, key.item],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute("INSERT INTO item_tag SELECT ?1,record_tag_record_id,record_tag_text FROM record_tag WHERE record_tag_record_id=?2",params![key.archive,key.item]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Accept original bytes only for the private Work stream, rejecting substitutions before advancing any cursor.
pub(crate) fn incoming(
    conn: &Connection,
    change: &ChangeEvent,
    canonical: &str,
    session: Session,
) -> Result<bool, Error> {
    let event = match Event::parse(canonical.to_owned()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if event.id().as_bytes() != *change.id.as_bytes()
        || event.body.recorded_at.as_millis() != change.recorded.as_millisecond()
    {
        return Err(Domain::Collision.into());
    }
    let existing = match conn
        .query_row(
            "SELECT event_json=?2 FROM event WHERE event_id=?1",
            params![change.id, canonical],
            |r| r.get::<_, bool>(0),
        )
        .optional()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match existing {
        Some(true) => return Ok(false),
        Some(false) => return Err(Domain::Collision.into()),
        None => {}
    }
    match super::work_replay::insert(conn, &event, session.work) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match track(conn, &event, session.work, change.author, false) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(true)
}
