//! Normalized task projection and bounded parent validation.

use crate::error::SillokError as Error;
use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, params};
use sillok_core::{
    Error as Domain,
    client::Ref,
    schedule::clock::millis,
    task::{Change, Event, Item, Kind, Status, valid},
};
use uuid::Uuid;

/// Storage names are independent of the position of enum variants.
pub fn status(value: Status) -> &'static str {
    match value {
        Status::Active => "active",
        Status::Blocked => "blocked",
        Status::Completed => "completed",
        Status::Open => "open",
    }
}

pub fn kind(value: Kind) -> &'static str {
    match value {
        Kind::Objective => "objective",
        Kind::Task => "task",
    }
}

/// Return the version that a form must have observed.
pub(crate) fn version(conn: &Connection, key: Ref) -> Result<Option<Uuid>, Error> {
    let value = match conn
        .query_row(
            "SELECT item_version FROM item WHERE item_archive_id=?1 AND item_id=?2",
            params![key.archive, key.item],
            |row| row.get(0),
        )
        .optional()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(value)
}

/// Ensure that a new parent exists, accepts this child and is not part of a cycle.
fn check_parent(conn: &Connection, archive: Uuid, item: &Item) -> Result<(), Error> {
    let parent = match item.parent {
        Some(value) => value,
        None => return Ok(()),
    };
    let allowed=match conn.query_row("SELECT EXISTS(SELECT 1 FROM item WHERE item_archive_id=?1 AND item_id=?2 AND item_reason IS NULL
        AND (item_kind='objective' OR ?3='task'))",params![archive,parent,kind(item.kind)],|r|r.get::<_,bool>(0)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !allowed {
        return Err(Domain::Reference.into());
    }
    let cycle=match conn.query_row("WITH RECURSIVE parents(id,depth) AS (SELECT ?2,1 UNION ALL SELECT item_parent_id,depth+1 FROM parents
        JOIN item ON item_archive_id=?1 AND item_id=id WHERE depth<10000 AND item_parent_id IS NOT NULL)
        SELECT EXISTS(SELECT 1 FROM parents WHERE id=?3 OR depth>=10000)",params![archive,parent,item.id],|r|r.get::<_,bool>(0)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if cycle {
        return Err(Domain::Invalid("parent cycle").into());
    }
    Ok(())
}

/// A write to a stale form cannot erase a peer's edit. Remote conflicts remain inspectable.
pub(crate) fn apply(conn: &Connection, event: &Event, local: bool) -> Result<(), Error> {
    let archive = event.archive;
    let (item, base) = match &event.change {
        Change::Save { item, base } => (item.id, *base),
        Change::Trash { item, base, .. } | Change::Restore { item, base, .. } => {
            (*item, Some(*base))
        }
        _ => return Err(Domain::Invalid("task change").into()),
    };
    let current = match version(conn, Ref { archive, item }) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if current != base {
        if local || current.is_none() || base.is_none() {
            return Err(Domain::Conflict.into());
        }
        // Tied siblings choose the greater event ID. Subsequent edits of the winning branch
        // are never overwritten by an unrelated stale edit.
        let previous = match current {
            Some(id) => id,
            None => return Err(Domain::Conflict.into()),
        };
        let old = match super::ledger::event(conn, archive, previous) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let old_base = match old.change {
            Change::Save { base, .. } => base,
            Change::Trash { base, .. } | Change::Restore { base, .. } => Some(base),
            _ => return Err(Domain::Conflict.into()),
        };
        if old_base != base || previous >= event.id {
            return Err(Domain::Conflict.into());
        }
        match super::ledger::flag(conn, archive, previous) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let at = millis(event.recorded);
    match &event.change {
        Change::Save { item, .. } => save(conn, archive, event.id, event.recorded, item),
        Change::Trash { reason, .. } => {
            if !valid(reason, 2048) {
                return Err(Domain::Invalid("retraction reason").into());
            }
            let changed = match conn.execute(
                "UPDATE item SET item_reason=?3,item_updated_ms=?4,item_version=?5
                WHERE item_archive_id=?1 AND item_id=?2 AND item_reason IS NULL",
                params![archive, item, reason, at, event.id],
            ) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if changed != 1 {
                return Err(Domain::Conflict.into());
            }
            Ok(())
        }
        Change::Restore {
            confirm_reminders, ..
        } => {
            let changed=match conn.execute("UPDATE item SET item_reason=NULL,item_updated_ms=?3,item_version=?4 WHERE item_archive_id=?1 AND item_id=?2 AND item_reason IS NOT NULL
                AND (?5 OR NOT EXISTS(SELECT 1 FROM preference WHERE preference_archive_id=?1 AND preference_item_id=?2 AND preference_enabled=1))",
                params![archive,item,at,event.id,confirm_reminders]) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if changed != 1 {
                return Err(Domain::Conflict.into());
            }
            Ok(())
        }
        _ => Err(Domain::Invalid("task edit").into()),
    }
}

/// Save scalars and both membership sets in the same transaction.
fn save(
    conn: &Connection,
    archive: Uuid,
    id: Uuid,
    at: Timestamp,
    item: &Item,
) -> Result<(), Error> {
    match item.validate() {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match check_parent(conn, archive, item) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let time = millis(at);
    let changed=match conn.execute("INSERT INTO item(item_archive_id,item_id,item_version,item_kind,item_title,item_purpose,item_note,item_status,item_parent_id,item_created_ms,item_updated_ms,item_due,item_icon,item_accent)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?10,?11,?12,?13)
        ON CONFLICT(item_archive_id,item_id) DO UPDATE SET item_version=excluded.item_version,item_title=excluded.item_title,
        item_purpose=excluded.item_purpose,item_note=excluded.item_note,item_status=excluded.item_status,item_parent_id=excluded.item_parent_id,
        item_updated_ms=excluded.item_updated_ms,item_due=excluded.item_due,item_icon=excluded.item_icon,item_accent=excluded.item_accent
        WHERE item_kind=excluded.item_kind AND item_reason IS NULL",params![archive,item.id,id,kind(item.kind),item.title,item.purpose,item.note,status(item.status),item.parent,time,item.due.map(|value|value.to_string()),item.icon,item.accent]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if changed != 1 {
        return Err(Domain::Conflict.into());
    }
    match conn.execute(
        "DELETE FROM item_tag WHERE item_tag_archive_id=?1 AND item_tag_item_id=?2",
        params![archive, item.id],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute(
        "DELETE FROM item_category WHERE item_category_archive_id=?1 AND item_category_item_id=?2",
        params![archive, item.id],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let mut tags = match conn.prepare_cached("INSERT INTO item_tag VALUES(?1,?2,?3)") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    for name in &item.tags {
        match tags.execute(params![archive, item.id, name]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    let mut categories = match conn.prepare_cached("INSERT INTO item_category VALUES(?1,?2,?3)") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    for category in &item.categories {
        match categories.execute(params![archive, item.id, category]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}
