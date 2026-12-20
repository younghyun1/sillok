//! Maintain the legacy projection in canonical order even when encrypted
//! batches from two writers reach the relay in the opposite order.
use crate::{
    domain::{
        event::{
            envelope::{Event, EventBody},
            kind::EventKind,
        },
        id::RecordId,
        record::Record,
        reducer::rules,
    },
    error::SillokError as Error,
    storage::sqlite::{events, rebuild, records, writes},
};
use rusqlite::{Connection, params};
use uuid::Uuid;

/// These indexes let an ordinary insertion prove it cannot change a prior move.
pub(super) fn install(conn: &Connection) -> Result<(), Error> {
    match conn.execute_batch(include_str!("../../migrations/vault/0004/work.sql")) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    super::replica::isolation::install(conn)
}

/// Adding a creation can resolve a former orphan or change how a cycle
/// is broken. Backfilled moves can affect other records in the same tree.
pub(super) fn insert(conn: &Connection, event: &Event, archive: Uuid) -> Result<(), Error> {
    let inserted = match events::insert(conn, event) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if !inserted {
        return Err(sillok_core::Error::Collision.into());
    }
    let body = &event.body;
    let Some(id) = body.kind.record_id() else {
        return Ok(());
    };
    if let Some(mut created) = rules::create(body) {
        let related=match conn.query_row("SELECT EXISTS(SELECT 1 FROM event WHERE event_record_id=?1 AND event_id<>?2)
            OR EXISTS(SELECT 1 FROM event INDEXED BY event_parent_idx WHERE event_kind IN ('record_moved','objective_added','task_recorded')
            AND json_extract(event_json,'$.kind.parent_id') IS NOT NULL AND unhex(json_extract(event_json,'$.kind.parent_id'),'-')=?1)",
            params![id,event.id()],|r|r.get::<_,bool>(0)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if related {
            return graph(conn, archive);
        }
        if let Some(parent) = created.parent {
            let known = match exists(conn, parent) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if !known {
                created.parent = None;
            }
        }
        return records::upsert(conn, &created);
    }
    let current = match records::fetch(conn, id) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    // A later creation finds this pending mutation using event_record_id.
    let Some(mut record) = current else {
        return Ok(());
    };
    match body.kind {
        EventKind::RecordMoved { parent_id, .. } => {
            let late=match conn.query_row("SELECT EXISTS(SELECT 1 FROM event INDEXED BY event_move_idx WHERE event_kind='record_moved'
                AND (event_recorded_at_ms,event_id)>(?1,?2))",params![body.recorded_at.as_millis(),event.id()],|r|r.get::<_,bool>(0)) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if late {
                return graph(conn, archive);
            }
            if let Some(parent) = parent_id {
                let known = match exists(conn, parent) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                if !known {
                    return Ok(());
                }
                let looped = match writes::is_self_or_descendant(conn, id, parent) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                if looped {
                    return graph(conn, archive);
                }
            }
            record.parent = parent_id;
            rules::touch(&mut record, body);
        }
        _ => {
            let late = match conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM event WHERE event_record_id=?1
                AND (event_recorded_at_ms,event_id)>(?2,?3))",
                params![id, body.recorded_at.as_millis(), event.id()],
                |r| r.get::<_, bool>(0),
            ) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if late {
                return reorder(conn, &record, archive);
            }
            if !rules::apply(&mut record, body) {
                return Ok(());
            }
        }
    }
    records::upsert(conn, &record)
}

/// An inactive parent remains part of the legacy graph.
fn exists(conn: &Connection, id: RecordId) -> Result<bool, Error> {
    let found = match conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM record WHERE record_id=?1)",
        [id],
        |r| r.get(0),
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(found)
}

/// Stream only this record's scalar edits. Successful historical moves
/// affect the update time and require the graph's original cycle decisions.
fn reorder(conn: &Connection, record: &Record, archive: Uuid) -> Result<(), Error> {
    let moved = match conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM event WHERE event_record_id=?1 AND event_kind='record_moved')",
        [record.id],
        |r| r.get::<_, bool>(0),
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if moved {
        return graph(conn, archive);
    }
    let birth=match conn.query_row("SELECT event_json FROM event WHERE event_record_id=?1 AND event_kind IN ('objective_added','task_recorded')
        ORDER BY event_recorded_at_ms,event_id LIMIT 1",[record.id],|r|r.get::<_,String>(0)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let body = match serde_json::from_str::<EventBody>(&birth) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Some(mut state) = rules::create(&body) else {
        return Err(sillok_core::Error::Reference.into());
    };
    state.parent = record.parent;
    let mut scan=match conn.prepare_cached("SELECT event_json FROM event WHERE event_record_id=?1 AND event_kind NOT IN ('objective_added','task_recorded')
        ORDER BY event_recorded_at_ms,event_id") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match scan.query([record.id]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    loop {
        let next = match rows.next() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let Some(row) = next else { break };
        let raw = match row.get_ref(0) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let bytes = match raw.as_str() {
            Ok(value) => value,
            Err(_) => return Err(sillok_core::Error::Reference.into()),
        };
        let event = match serde_json::from_str::<EventBody>(bytes) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        rules::apply(&mut state, &event);
    }
    drop(rows);
    drop(scan);
    records::upsert(conn, &state)
}

/// The sender's item is indexed by the caller after logging. Other
/// affected records can only have changed parent and last movement time.
pub(super) fn parents(conn: &Connection, archive: Uuid) -> Result<(), Error> {
    match conn.execute("UPDATE item SET item_parent_id=record_parent_record_id,item_updated_ms=record_updated_at_ms
        FROM record WHERE item_archive_id=?1 AND item_id=record_id
        AND (item_parent_id IS NOT record_parent_record_id OR item_updated_ms<>record_updated_at_ms)",[archive]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Use the same bounded disk-backed replay as doctor and imports.
fn graph(conn: &Connection, archive: Uuid) -> Result<(), Error> {
    match rebuild::rebuild(conn) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    parents(conn, archive)
}
