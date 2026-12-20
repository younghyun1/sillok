//! Validate, append and update the Work projection in one immediate transaction.

use rusqlite::Connection;
#[cfg(not(target_arch = "wasm32"))]
use rusqlite::OptionalExtension;
#[cfg(not(target_arch = "wasm32"))]
use rusqlite::TransactionBehavior;

use crate::domain::event::context::WorkContext;
#[cfg(not(target_arch = "wasm32"))]
use crate::domain::event::envelope::Event;
#[cfg(not(target_arch = "wasm32"))]
use crate::domain::event::kind::EventKind;
use crate::domain::id::RecordId;
#[cfg(not(target_arch = "wasm32"))]
use crate::domain::record::{Record, RecordKind, RecordStatus};
#[cfg(not(target_arch = "wasm32"))]
use crate::domain::reducer::rules;
use crate::domain::time::Timestamp;
use crate::error::SillokError;
#[cfg(not(target_arch = "wasm32"))]
use crate::storage::sqlite::events;
#[cfg(not(target_arch = "wasm32"))]
use crate::storage::sqlite::open::Store;
#[cfg(not(target_arch = "wasm32"))]
use crate::storage::sqlite::records;

/// Upper bound on ancestor walks; far above any real tree depth.
const MAX_DEPTH: i64 = 10_000;

/// Who, when, and where for a new event.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Stamp {
    pub event_at: Timestamp,
    pub recorded_at: Timestamp,
    /// Whether `event_at` came from `--at`; otherwise it follows `recorded_at`.
    pub backfilled: bool,
    pub actor: String,
    pub context: WorkContext,
}

/// Now, or the earliest instant after `floor`, whichever is later; never
/// earlier than the caller's own stamp.
pub fn next_recorded_at(stamped: Timestamp, floor: Option<Timestamp>) -> Timestamp {
    let now = Timestamp::now().max(stamped);
    match floor {
        Some(value) if value >= now => Timestamp::from_millis(value.as_millis().saturating_add(1)),
        Some(_) | None => now,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn updated_at(
    conn: &Connection,
    id: RecordId,
    vault: bool,
) -> Result<Option<Timestamp>, SillokError> {
    match conn
        .query_row(
            if vault {
                "SELECT event_recorded_at_ms FROM event WHERE event_record_id=?1 ORDER BY event_recorded_at_ms DESC,event_id DESC LIMIT 1"
            }else{"SELECT record_updated_at_ms FROM record WHERE record_id = ?1"},
            [id],
            |row| row.get::<_, i64>(0),
        )
        .optional()
    {
        Ok(value) => Ok(value.map(Timestamp::from_millis)),
        Err(error) => Err(error.into()),
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Store {
    /// Appends one event and returns the record it produced or changed.
    pub fn append(&mut self, stamp: Stamp, kind: EventKind) -> Result<Record, SillokError> {
        match self.append_all(stamp, vec![kind]) {
            Ok(mut records) => match records.pop() {
                Some(record) => Ok(record),
                None => Err(SillokError::operation(
                    "invalid_event",
                    "append produced no record",
                )),
            },
            Err(error) => Err(error),
        }
    }

    /// Appends several events in one transaction: all are stored or none.
    pub fn append_all(
        &mut self,
        stamp: Stamp,
        kinds: Vec<EventKind>,
    ) -> Result<Vec<Record>, SillokError> {
        let tx = match self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut records = Vec::with_capacity(kinds.len());
        let mut source = Some(stamp);
        let mut commands = kinds.into_iter().peekable();
        while let Some(kind) = commands.next() {
            // A legacy Event owns its context. Only earlier members of a batch require a copy.
            let stamp = match source.take() {
                Some(stamp) => stamp,
                None => {
                    return Err(SillokError::operation(
                        "invalid_batch",
                        "missing batch context",
                    ));
                }
            };
            if commands.peek().is_some() {
                source = Some(stamp.clone());
            }
            match append_in(&tx, stamp, kind, self.vault_work) {
                Ok(record) => records.push(record),
                Err(error) => return Err(error),
            }
        }
        match tx.commit() {
            Ok(()) => Ok(records),
            Err(error) => Err(error.into()),
        }
    }
}

/// Validates and stores one event inside the caller's write transaction.
#[cfg(not(target_arch = "wasm32"))]
fn append_in(
    conn: &Connection,
    stamp: Stamp,
    kind: EventKind,
    scope: Option<(uuid::Uuid, uuid::Uuid)>,
) -> Result<Record, SillokError> {
    // Replay orders writes by recorded_at, so it is taken only once this
    // process holds the write lock and is kept above the target record's
    // updated_at. Otherwise a writer that waited on the lock, or a synced
    // event from a machine whose clock runs ahead, would make the live
    // projection disagree with a replay of the same events.
    let floor = match kind.created_kind() {
        Some(_) => None,
        None => match kind.record_id() {
            Some(id) => match updated_at(conn, id, scope.is_some()) {
                Ok(value) => value,
                Err(error) => return Err(error),
            },
            None => None,
        },
    };
    let recorded_at = next_recorded_at(stamp.recorded_at, floor);
    let event_at = match stamp.backfilled {
        true => stamp.event_at,
        false => recorded_at,
    };
    let event = match Event::create(event_at, recorded_at, stamp.actor, stamp.context, kind) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let record = match next_state(conn, &event) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if let Err(error) = events::insert(conn, &event) {
        return Err(error);
    }
    match records::upsert(conn, &record) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    if let Some((archive, account)) = scope {
        match crate::vault::work::track(conn, &event, archive, account, true) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(record)
}

/// Validates the event against current state and computes the new record.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn next_state(conn: &Connection, event: &Event) -> Result<Record, SillokError> {
    let body = &event.body;
    if let Some(kind) = body.kind.created_kind() {
        let parent = match &body.kind {
            EventKind::ObjectiveAdded { parent_id, .. }
            | EventKind::TaskRecorded { parent_id, .. } => *parent_id,
            _ => None,
        };
        if let Some(parent_id) = parent
            && let Err(error) = check_parent(conn, kind, parent_id)
        {
            return Err(error);
        }
        return match rules::create(body) {
            Some(record) => Ok(record),
            None => Err(SillokError::operation(
                "invalid_event",
                "creation event has no record",
            )),
        };
    }
    let record_id = match body.kind.record_id() {
        Some(value) => value,
        None => {
            return Err(SillokError::operation(
                "invalid_event",
                "event has no record",
            ));
        }
    };
    let mut record = match records::fetch(conn, record_id) {
        Ok(Some(value)) => value,
        Ok(None) => return Err(SillokError::RecordNotFound(record_id.to_string())),
        Err(error) => return Err(error),
    };
    match &body.kind {
        EventKind::RecordRestored { .. } => {
            if record.status != RecordStatus::Retracted {
                return Err(SillokError::operation(
                    "not_retracted",
                    format!("record `{record_id}` is not retracted"),
                ));
            }
        }
        _ => {
            if record.status == RecordStatus::Retracted {
                return Err(SillokError::RecordRetracted(record_id.to_string()));
            }
        }
    }
    match &body.kind {
        EventKind::RecordMoved { parent_id, .. } => {
            if let Some(parent) = parent_id {
                if let Err(error) = check_parent(conn, record.kind, *parent) {
                    return Err(error);
                }
                match is_self_or_descendant(conn, record_id, *parent) {
                    Ok(true) => {
                        return Err(SillokError::operation(
                            "parent_cycle",
                            format!("moving `{record_id}` under `{parent}` would create a cycle"),
                        ));
                    }
                    Ok(false) => {}
                    Err(error) => return Err(error),
                }
            }
            record.parent = *parent_id;
            rules::touch(&mut record, body);
        }
        _ => {
            rules::apply(&mut record, body);
        }
    }
    Ok(record)
}

/// Parents must exist and be visible; objectives nest only under objectives.
#[cfg(not(target_arch = "wasm32"))]
fn check_parent(
    conn: &Connection,
    child: RecordKind,
    parent_id: RecordId,
) -> Result<(), SillokError> {
    let parent = match records::fetch(conn, parent_id) {
        Ok(Some(value)) => value,
        Ok(None) => return Err(SillokError::RecordNotFound(parent_id.to_string())),
        Err(error) => return Err(error),
    };
    if parent.status == RecordStatus::Retracted {
        return Err(SillokError::RecordRetracted(parent_id.to_string()));
    }
    if child == RecordKind::Objective && parent.kind != RecordKind::Objective {
        return Err(SillokError::operation(
            "invalid_parent",
            format!("objective parent `{parent_id}` must be an objective"),
        ));
    }
    Ok(())
}

/// Walks up from `candidate`; true when it reaches `record`.
pub(crate) fn is_self_or_descendant(
    conn: &Connection,
    record: RecordId,
    candidate: RecordId,
) -> Result<bool, SillokError> {
    // Traverse IDs only. The depth ceiling also terminates corrupt cycles outside this branch.
    let mut statement = match conn.prepare_cached(
        "WITH RECURSIVE path(node,depth) AS (
        SELECT ?1,1 UNION ALL
        SELECT record_parent_record_id,depth+1 FROM path JOIN record ON record_id=node
        WHERE depth<?3 AND record_parent_record_id IS NOT NULL
    ) SELECT EXISTS(SELECT 1 FROM path WHERE node=?2 OR depth>=?3)",
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let blocked = match statement
        .query_row(rusqlite::params![candidate, record, MAX_DEPTH], |row| {
            row.get(0)
        }) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(blocked)
}
