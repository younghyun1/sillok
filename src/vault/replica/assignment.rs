//! Correct unused browser defaults when authenticated Work history identifies a reversed invitation.
//! Archive names never leave the vault. Old pairing codes identify a stream but omit its local use.
use super::keys::{self, Pinned};
use crate::error::SillokError as Error;
use rusqlite::{Connection, params};
use sillok_core::{
    policy::Role,
    task::{Change, Event},
};
use sillok_wire::directory::Head;
use uuid::Uuid;

/// Native clients can have CLI and Git writers. Only browser discovery opts into reassignment.
pub(super) enum Layout<'a> {
    Fixed,
    Browser(Option<&'a Head>),
}

/// A signature proves the operation's origin. A local label, a relay count or an invitation
/// alone can never move a slot. Normal pages do not need any additional storage reads.
pub(super) fn resolve(
    conn: &Connection,
    layout: Layout<'_>,
    account: Uuid,
    work: Uuid,
    personal: Uuid,
    pin: Pinned,
    events: &[(Event, Role)],
) -> Result<bool, Error> {
    let Layout::Browser(other) = layout else {
        return Ok(false);
    };
    if pin.scope.archive == work
        || !events
            .iter()
            .any(|(event, _)| event.work.is_some() || matches!(event.change, Change::Legacy { .. }))
    {
        return Ok(false);
    }
    if pin.scope.archive != personal
        || pin.role != Role::Owner
        || pin.cursor.position != 0
        || events.iter().any(|(event, role)| {
            *role != Role::Owner || event.author != account || event.archive != personal
        })
    {
        return Err(conflict());
    }

    // An empty local page is insufficient. A connected counterpart must also have a matching,
    // currently empty remote head. A withdrawn archive must never look like a fresh local slot.
    let current = match keys::pinned(conn, work, account) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match (current, other) {
        (Some(local), Some(head))
            if head.accepted
                && !head.blocked
                && head.role == Role::Owner
                && local.role == Role::Owner
                && local.scope == head.scope
                && local.pin == head.pin
                && local.cursor == head.cursor
                && head.cursor.position == 0
                && head.since == 1
                && head.after == 0 => {}
        (None, None) => {}
        _ => return Err(conflict()),
    }
    match vacant(conn, account, work, personal, current.is_some()) {
        Ok(true) => {}
        Ok(false) => return Err(conflict()),
        Err(error) => return Err(error),
    }
    match exchange(conn, work, personal) {
        Ok(()) => Ok(true),
        Err(error) => Err(error),
    }
}

/// Refuse drafts, local edits, previously imported history, partial grants and foreign members.
/// Only the two built-in private defaults are eligible, never separate or shared lists.
fn vacant(
    conn: &Connection,
    account: Uuid,
    work: Uuid,
    personal: Uuid,
    linked: bool,
) -> Result<bool, Error> {
    let sql = "SELECT
        EXISTS(SELECT 1 FROM archive WHERE archive_id=?1 AND archive_kind='work' AND archive_partial=0)
        AND EXISTS(SELECT 1 FROM archive WHERE archive_id=?2 AND archive_kind='personal' AND archive_partial=0)
        AND NOT EXISTS(SELECT 1 FROM member WHERE member_archive_id IN (?1,?2)
            AND (member_account_id<>?3 OR member_role<>'owner'))
        AND EXISTS(SELECT 1 FROM member WHERE member_archive_id=?2 AND member_epoch=1 AND member_account_id=?3)
        AND NOT EXISTS(SELECT 1 FROM ledger WHERE ledger_archive_id IN (?1,?2))
        AND NOT EXISTS(SELECT 1 FROM item WHERE item_archive_id IN (?1,?2))
        AND NOT EXISTS(SELECT 1 FROM draft WHERE draft_archive_id IN (?1,?2))
        AND NOT EXISTS(SELECT 1 FROM event)
        AND NOT EXISTS(SELECT 1 FROM destination WHERE destination_archive_id IN (?1,?2)
            AND (destination_kind<>'service' OR destination_pending<>0 OR destination_position<>0))
        AND EXISTS(SELECT 1 FROM destination WHERE destination_archive_id=?1)=?4
        AND EXISTS(SELECT 1 FROM membership WHERE membership_archive_id=?1)=?4";
    match conn.query_row(sql, params![work, personal, account, linked], |row| {
        row.get(0)
    }) {
        Ok(value) => Ok(value),
        Err(error) => Err(error.into()),
    }
}

/// The unique index permits one of each default. Use a temporary kind inside the same transaction
/// as the incoming page. Never rewrite a stream ID, key, membership, receipt or custom label.
fn exchange(conn: &Connection, work: Uuid, personal: Uuid) -> Result<(), Error> {
    if conn.is_autocommit() {
        return Err(conflict());
    }
    for (sql, id) in [
        ("UPDATE archive SET archive_kind='private' WHERE archive_id=?1 AND archive_kind='work'", work),
        ("UPDATE archive SET archive_kind='work', archive_name=CASE archive_name WHEN 'Personal' THEN 'Work' ELSE archive_name END
          WHERE archive_id=?1 AND archive_kind='personal'", personal),
        ("UPDATE archive SET archive_kind='personal', archive_name=CASE archive_name WHEN 'Work' THEN 'Personal' ELSE archive_name END
          WHERE archive_id=?1 AND archive_kind='private'", work),
    ] {
        match conn.execute(sql, [id]) {
            Ok(1) => {}
            Ok(_) => return Err(conflict()),
            Err(error) => return Err(error.into()),
        }
    }
    match conn.execute(
        "UPDATE store_meta SET store_meta_value=?1 WHERE store_meta_key='archive_id'",
        [personal.to_string()],
    ) {
        Ok(1) => {}
        Ok(_) => return Err(conflict()),
        Err(error) => return Err(error.into()),
    }
    match conn.execute(
        "UPDATE profile SET profile_generation=profile_generation+1",
        [],
    ) {
        Ok(1) => Ok(()),
        Ok(_) => Err(conflict()),
        Err(error) => Err(error.into()),
    }
}

fn conflict() -> Error {
    Error::operation(
        "work_assignment_conflict",
        "Work history needs the Work archive. The current assignments cannot be changed safely.",
    )
}
