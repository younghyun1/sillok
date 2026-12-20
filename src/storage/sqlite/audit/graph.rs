//! Resolve the creation forest and order-sensitive moves on the encrypted
//! scratch database. Walk parents with indexed queries, never one call per edge.
use super::events::invalid;
use crate::{
    domain::id::{EventId, RecordId},
    error::SillokError as Error,
    storage::sqlite::rebuild::RebuildSummary,
};
use rusqlite::{Connection, OptionalExtension, params};

/// Match the reducer's missing-parent and minimum-cycle-member policy.
pub(super) fn resolve(db: &Connection, report: &mut RebuildSummary) -> Result<(), Error> {
    let mut missing = match db.prepare(
        "SELECT child.node_id,child.node_parent_id FROM node child
        WHERE child.node_parent_id IS NOT NULL AND NOT EXISTS
        (SELECT 1 FROM node parent WHERE parent.node_id=child.node_parent_id)
        ORDER BY child.node_id LIMIT 20",
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let rows = match missing.query_map([], |r| <(RecordId, RecordId)>::try_from(r)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    for row in rows {
        let (id, parent) = match row {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        report
            .warn(|| format!("record `{id}` points at missing parent `{parent}`. Shown top-level"));
    }
    drop(missing);
    match db.execute(
        "UPDATE node AS child SET node_parent_id=NULL,node_ancestor_id=NULL
        WHERE node_parent_id IS NOT NULL AND NOT EXISTS
        (SELECT 1 FROM node parent WHERE parent.node_id=child.node_parent_id)",
        [],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    // Double the distance to the ancestor each pass. Once the distance
    // exceeds the node count, every surviving pointer lands inside a cycle.
    let mut distance = 1usize;
    while distance <= report.records {
        let pending=match db.execute("UPDATE node AS child SET node_ancestor_id=(
            SELECT parent.node_ancestor_id FROM node parent WHERE parent.node_id=child.node_ancestor_id)
            WHERE child.node_ancestor_id IS NOT NULL",[]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if pending == 0 {
            break;
        }
        distance = distance.saturating_mul(2);
    }
    match cycles(db, report) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    moves(db, report)
}

/// Each unresolved component has exactly one cycle. Mark all pointers landing
/// on that cycle resolved before detaching its lowest identifier.
fn cycles(db: &Connection, report: &mut RebuildSummary) -> Result<(), Error> {
    match db.execute(
        "CREATE TABLE orbit(orbit_id BLOB PRIMARY KEY) STRICT, WITHOUT ROWID",
        [],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    loop {
        let anchor = match db
            .query_row(
                "SELECT node_ancestor_id FROM node WHERE node_ancestor_id IS NOT NULL LIMIT 1",
                [],
                |r| r.get::<_, RecordId>(0),
            )
            .optional()
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let anchor = match anchor {
            Some(id) => id,
            None => break,
        };
        match db.execute(
            "WITH RECURSIVE path(id) AS (
            SELECT ?1 UNION ALL SELECT node_parent_id FROM node JOIN path ON node_id=id
            WHERE node_parent_id IS NOT NULL AND node_parent_id<>?1)
            INSERT INTO orbit SELECT id FROM path",
            [anchor],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let breaker = match db.query_row("SELECT min(orbit_id) FROM orbit", [], |r| {
            r.get::<_, RecordId>(0)
        }) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match db.execute("UPDATE node SET node_ancestor_id=NULL WHERE node_ancestor_id IN (SELECT orbit_id FROM orbit)",[]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match db.execute(
            "UPDATE node SET node_parent_id=NULL WHERE node_id=?",
            [breaker],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match db.execute("DELETE FROM orbit", []) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        report.warn(|| format!("record `{breaker}` closed a parent cycle. Shown top-level"));
    }
    Ok(())
}

/// A valid move changes only the final parent and monotonic update time.
/// Apply in global replay order even though other edits are grouped by item.
fn moves(db: &Connection, report: &mut RebuildSummary) -> Result<(), Error> {
    let mut scan=match db.prepare("SELECT movement_id,movement_record_id,movement_target_id,movement_at_ms FROM movement ORDER BY movement_position") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut validate=match db.prepare("WITH RECURSIVE ancestor(id) AS (
        SELECT node_id FROM node WHERE node_id=?2
        UNION ALL SELECT node_parent_id FROM node JOIN ancestor ON node_id=id WHERE node_parent_id IS NOT NULL)
        SELECT EXISTS(SELECT 1 FROM node WHERE node_id=?1),
            ?2 IS NULL OR EXISTS(SELECT 1 FROM node WHERE node_id=?2),
            EXISTS(SELECT 1 FROM ancestor WHERE id=?1)") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut update =
        match db.prepare("UPDATE node SET node_parent_id=?,node_moved_ms=? WHERE node_id=?") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
    let moves = match scan.query_map([], |r| {
        <(EventId, RecordId, Option<RecordId>, i64)>::try_from(r)
    }) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    for row in moves {
        let (event, id, parent, at) = match row {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let (exists, found, cycle) =
            match validate.query_row(params![id, parent], |r| <(bool, bool, bool)>::try_from(r)) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
        if !exists {
            report.warn(|| format!("event `{event}` targets missing record `{id}`"));
        } else if !found {
            report.warn(|| format!("move `{event}` points at a missing parent. Skipped"));
        } else if cycle {
            report.warn(|| format!("move `{event}` would create a cycle. Skipped"));
        } else {
            let changed = match update.execute(params![parent, at, id]) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if changed != 1 {
                return Err(invalid());
            }
        }
    }
    Ok(())
}
