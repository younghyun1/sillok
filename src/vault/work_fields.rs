//! Fields introduced in the GUI survive partial CLI changes.
use super::{items, ledger};
use crate::error::SillokError as Error;
use rusqlite::{Connection, OptionalExtension, params};
use sillok_core::{
    Error as Domain,
    client::Ref,
    task::{Change, Event, Item},
};
use uuid::Uuid;

/// A derived CLI event ID is never a form revision. Ignore notification
/// preferences and schedule history when locating the last content edit.
pub(super) fn latest(conn: &Connection, key: Ref) -> Result<Uuid, Error> {
    let revision=match conn.query_row("SELECT ledger_id FROM ledger WHERE ledger_archive_id=?1 AND ledger_item_id=?2
        AND (ledger_legacy_id IS NOT NULL OR ledger_label IN ('Created','Edited','Moved to Trash','Restored'))
        ORDER BY ledger_recorded_ms DESC,ledger_id DESC LIMIT 1",params![key.archive,key.item],|r|r.get(0)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(revision)
}

/// Queue the displaced GUI revision for review without removing history.
/// A CLI patch may have changed only a tag, so retain it as ordinary history.
pub(super) fn conflict(conn: &Connection, key: Ref, event: &Event) -> Result<(), Error> {
    let base = match event.change {
        Change::Save { base, .. } => base,
        Change::Trash { base, .. } | Change::Restore { base, .. } => Some(base),
        _ => return Err(Domain::Reference.into()),
    };
    let previous = match items::version(conn, key) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if previous == base {
        return Ok(());
    }
    let Some(prior) = previous else { return Ok(()) };
    let head = match latest(conn, key) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if head != event.id {
        return ledger::flag(conn, key.archive, event.id);
    }
    match conn.execute("UPDATE ledger SET ledger_conflict=1 WHERE ledger_archive_id=?1 AND ledger_id=?2 AND ledger_body IS NOT NULL",
        params![key.archive,prior]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// GUI-only state is selected by the latest save. A newer CLI change
/// must not suppress a concurrent due date or remove the user's categories.
pub(super) fn decorate(
    conn: &Connection,
    key: Ref,
    incoming: Option<(Uuid, &Item)>,
) -> Result<(), Error> {
    let newest = match conn
        .query_row(
            "SELECT ledger_id FROM ledger WHERE ledger_archive_id=?1 AND ledger_item_id=?2
        AND ledger_label IN ('Created','Edited') AND ledger_body IS NOT NULL
        ORDER BY ledger_recorded_ms DESC,ledger_id DESC LIMIT 1",
            params![key.archive, key.item],
            |r| r.get::<_, Uuid>(0),
        )
        .optional()
    {
        Ok(Some(value)) => value,
        Ok(None) => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let from_log;
    let item = match incoming {
        Some((revision, values)) if revision == newest => values,
        _ => {
            let entry = match ledger::event(conn, key.archive, newest) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let Change::Save { item, .. } = entry.change else {
                return Err(Domain::Reference.into());
            };
            from_log = item;
            &from_log
        }
    };
    let rows = match conn.execute(
        "UPDATE item SET item_due=?3,item_icon=?4,item_accent=?5
        WHERE item_archive_id=?1 AND item_id=?2",
        params![
            key.archive,
            key.item,
            item.due.map(|date| date.to_string()),
            item.icon,
            item.accent
        ],
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if rows == 0 {
        return Ok(());
    }
    items::categories(conn, key.archive, item, false)
}
