//! Keep compact observed-version links next to immutable edits. Comparing a
//! late branch needs only the path to the fork, never every item in the list.
use super::{ledger, preferences};
use crate::error::SillokError as Error;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use sillok_core::{
    Error as Domain,
    task::{Change, Event},
};
use uuid::Uuid;

/// Index an older encrypted development profile in one atomic transition.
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

/// Empty on first enrollment. Old legacy rows are intentional roots and
/// already have their own typed Work event indexes.
pub(super) fn install(conn: &Connection) -> Result<(), Error> {
    match conn.execute_batch(include_str!("../../migrations/vault/0004/lineage.sql")) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let mut query = match conn.prepare(
        "SELECT ledger_body FROM ledger WHERE ledger_body IS NOT NULL ORDER BY ledger_sequence",
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match query.query([]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    loop {
        let next = match rows.next() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let row = match next {
            Some(row) => row,
            None => break,
        };
        let body = match row.get_ref(0) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let bytes = match body.as_blob() {
            Ok(value) => value,
            Err(_) => return Err(Domain::Reference.into()),
        };
        let event = match ledger::decode(bytes) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match track(conn, &event) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if matches!(event.change, Change::Remind { .. }) {
            match preferences::materialize(conn, &event, false) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
    }
    match conn.execute_batch(include_str!("../../migrations/vault/0004/review.sql")) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    super::briefing::install(conn)
}

/// A local-only queue can be added without any rewriting of signed edits.
pub(super) fn review(conn: &mut Connection) -> Result<(), Error> {
    let tx = match conn.transaction_with_behavior(TransactionBehavior::Immediate) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match tx.execute_batch(include_str!("../../migrations/vault/0004/review.sql")) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match super::briefing::install(&tx) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match tx.commit() {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// One namespace for each independently editable property of an item.
pub(super) fn link(change: &Change) -> Option<(&'static str, Uuid, Option<Uuid>, bool)> {
    match change {
        Change::Save { item, base } => Some(("item", item.id, *base, true)),
        Change::Trash { item, base, .. } => Some(("item", *item, Some(*base), false)),
        Change::Restore { item, base, .. } => Some(("item", *item, Some(*base), true)),
        Change::Schedule { item, base, plan } => Some(("schedule", *item, *base, plan.is_some())),
        Change::Remind {
            item,
            base,
            settings,
            ..
        } => Some(("reminder", *item, *base, settings.enabled)),
        Change::Group { category, base } => Some(("category", category.id, *base, true)),
        Change::Ungroup { category, base } => Some(("category", *category, Some(*base), false)),
        Change::Filter { view, base } => Some(("view", view.id, *base, true)),
        Change::Forget { view, base } => Some(("view", *view, Some(*base), false)),
        _ => None,
    }
}

/// A remote child of an unseen parent may arrive through the second transport.
/// Keep the edge, but never let one object consume another object's revision.
pub(super) fn track(conn: &Connection, event: &Event) -> Result<(), Error> {
    let (kind, subject, parent, enabled) = match link(&event.change) {
        Some(value) => value,
        None => return Ok(()),
    };
    if parent == Some(event.id) || subject.is_nil() {
        return Err(Domain::Reference.into());
    }
    let archive = event.archive;
    match conn.execute(
        "INSERT INTO lineage SELECT ?1,?2,?3,?4,?5,?6,
        NOT EXISTS(SELECT 1 FROM lineage WHERE lineage_archive_id=?1 AND lineage_parent_id=?2
            AND lineage_kind=?4 AND lineage_subject_id=?3)
        AND NOT EXISTS(SELECT 1 FROM observation WHERE observation_archive_id=?1
            AND observation_item_id=?3 AND observation_parent_id=?2 AND ?4='reminder')",
        params![archive, event.id, subject, kind, parent, enabled],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    if let Some(id) = parent {
        match conn.execute(
            "UPDATE lineage SET lineage_leaf=0 WHERE lineage_archive_id=? AND lineage_version_id=?
            AND lineage_subject_id=? AND lineage_kind=?",
            params![archive, id, subject, kind],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    if let Change::Remind { seen, .. } = &event.change {
        match preferences::observe(conn, event, subject, parent, seen) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// The active child is chosen at the fork. A sequence of later edits on a
/// losing branch cannot override the original outcome by arriving last.
pub(super) fn choose(
    conn: &Connection,
    event: &Event,
    current: Option<Uuid>,
    local: bool,
) -> Result<(), Error> {
    let (kind, subject, parent, enabled) = match link(&event.change) {
        Some(value) => value,
        None => return Err(Domain::Reference.into()),
    };
    if current == parent {
        return Ok(());
    }
    let current = match current {
        Some(id) if !local => id,
        _ => return Err(Domain::Conflict.into()),
    };
    let bind = params![event.archive, current, kind, subject, parent];
    let sibling = match conn
        .query_row(
            &format!("{PATH} SELECT id,enabled FROM branch WHERE parent IS ?5 LIMIT 1"),
            bind,
            |r| <(Uuid, bool)>::try_from(r),
        )
        .optional()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (id, prior) = match sibling {
        Some(value) => value,
        None => return Err(Domain::Conflict.into()),
    };
    // Deleting a routine or task wins over a concurrent edit. A deliberate
    // restore must name the winning deletion.
    if (!enabled, event.id) <= (!prior, id) {
        return Err(Domain::Conflict.into());
    }
    match conn.execute(
        &format!(
            "{PATH} UPDATE ledger SET ledger_conflict=1 WHERE ledger_archive_id=?1
        AND ledger_id IN (SELECT id FROM branch)"
        ),
        bind,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Stop at the first common parent. UNION also bounds malformed cycles.
const PATH:&str="WITH RECURSIVE branch(id,parent,enabled) AS (
    SELECT lineage_version_id,lineage_parent_id,lineage_enabled FROM lineage WHERE
    lineage_archive_id=?1 AND lineage_version_id=?2 AND lineage_kind=?3 AND lineage_subject_id=?4
    UNION
    SELECT lineage_version_id,lineage_parent_id,lineage_enabled FROM lineage JOIN branch ON lineage_version_id=parent
    WHERE lineage_archive_id=?1 AND lineage_kind=?3 AND lineage_subject_id=?4 AND parent IS NOT ?5)";

/// A competing branch can have more than one successor. Reactivate effective
/// ancestors of the winner only. Equal boundaries choose the younger revision.
pub(super) fn timeline(
    conn: &Connection,
    archive: Uuid,
    item: Uuid,
    winner: Uuid,
) -> Result<(), Error> {
    match conn.execute("WITH RECURSIVE path(revision,parent,fence,active) AS (
        SELECT schedule_revision,schedule_parent,schedule_boundary_ms,1 FROM schedule
            WHERE schedule_archive_id=?1 AND schedule_item_id=?2 AND schedule_revision=?3
        UNION ALL SELECT schedule_revision,schedule_parent,min(schedule_boundary_ms,fence),schedule_boundary_ms<fence
            FROM path JOIN schedule ON schedule_revision=parent
            WHERE schedule_archive_id=?1 AND schedule_item_id=?2)
        UPDATE schedule SET schedule_active=schedule_revision IN (SELECT revision FROM path WHERE active=1)
            WHERE schedule_archive_id=?1 AND schedule_item_id=?2",params![archive,item,winner]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute("UPDATE ledger SET ledger_conflict=1 WHERE ledger_archive_id=?1
        AND ledger_id IN (SELECT outcome_id FROM outcome JOIN schedule ON schedule_archive_id=outcome_archive_id
            AND schedule_revision=outcome_revision JOIN ledger loser ON loser.ledger_archive_id=schedule_archive_id
            AND loser.ledger_id=schedule_revision AND loser.ledger_conflict=1
            WHERE outcome_archive_id=?1 AND schedule_item_id=?2 AND schedule_active=0)",params![archive,item]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute("UPDATE outcome SET outcome_winner=0,outcome_amount=0 WHERE outcome_archive_id=?1
        AND outcome_revision IN (SELECT schedule_revision FROM schedule WHERE schedule_archive_id=?1 AND schedule_item_id=?2
        AND schedule_active=0)",params![archive,item]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
