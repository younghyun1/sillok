//! Validate denormalized event columns while staging canonical rows in replay order.
use crate::{
    domain::{
        event::{
            context::WorkContext,
            envelope::{EventBody, MAX_EVENT_BYTES},
            kind::EventKind,
        },
        id::{EventId, RecordId},
    },
    error::SillokError as Error,
    storage::sqlite::rebuild::RebuildSummary,
};
use rusqlite::{Connection, Row, params, types::ValueRef};

/// Decode columns by reference. Dates, kind, context and both IDs participate
/// in filtering or playback, so validation must cover all of them.
fn decode(row: &Row<'_>) -> Result<EventBody, Error> {
    let raw = match bytes(row, 0) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if raw.len() > MAX_EVENT_BYTES {
        return Err(invalid());
    }
    let body = match serde_json::from_slice::<EventBody>(raw) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let id = match row.get::<_, EventId>(1) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let record = match row.get::<_, Option<RecordId>>(2) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let occurred = match row.get::<_, i64>(3) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let recorded = match row.get::<_, i64>(4) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let label = match bytes(row, 5) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let json = match bytes(row, 6) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let context = match serde_json::from_slice::<WorkContext>(json) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if body.event_id != id
        || body.event_at.as_millis() != occurred
        || body.recorded_at.as_millis() != recorded
        || context != body.context
        || !matches!(body.kind, EventKind::Unknown)
            && (body.kind.record_id() != record || label != body.kind.label().as_bytes())
    {
        return Err(invalid());
    }
    Ok(body)
}

/// Ordered insertion gives duplicate creations and interleaved moves a stable
/// winner even when the source was backfilled or merged out of arrival order.
pub(super) fn collect(
    source: &Connection,
    db: &Connection,
    report: &mut RebuildSummary,
) -> Result<(), Error> {
    let invalid_context = match source.query_row(
        "SELECT EXISTS(SELECT 1 FROM work_context
        WHERE work_context_cwd IS NOT json_extract(work_context_json,'$.cwd') OR
            work_context_git_root IS NOT json_extract(work_context_json,'$.git_root') OR
            work_context_session IS NOT json_extract(work_context_json,'$.session'))",
        [],
        |r| r.get::<_, bool>(0),
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if invalid_context {
        return Err(invalid());
    }
    let mut scan=match source.prepare("SELECT event_json,event_id,event_record_id,event_occurred_at_ms,
        event_recorded_at_ms,event_kind,work_context_json
        FROM event INDEXED BY event_recorded_idx LEFT JOIN work_context ON work_context_id=event_work_context_id
        ORDER BY event_recorded_at_ms,event_id") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut birth = match db.prepare(
        "INSERT INTO node(node_id,node_parent_id,node_ancestor_id,node_birth)
            VALUES(?1,?2,?2,?3) ON CONFLICT(node_id) DO NOTHING",
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut movement = match db.prepare("INSERT INTO movement VALUES(?,?,?,?,?)") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut edit = match db.prepare("INSERT INTO edit VALUES(?,?,?)") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match scan.query([]) {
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
        let event = match decode(row) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let raw = match bytes(row, 0) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        report.events += 1;
        let position = report.events as i64;
        match event.kind {
            EventKind::Unknown => report.unknown_events += 1,
            EventKind::ObjectiveAdded {
                record_id,
                parent_id,
                ..
            }
            | EventKind::TaskRecorded {
                record_id,
                parent_id,
                ..
            } => {
                let made = match birth.execute(params![record_id, parent_id, raw]) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                if made == 0 {
                    report.warn(||format!("record `{record_id}` has more than one creation event. Kept the earliest"));
                }
                report.records += made;
            }
            EventKind::RecordMoved {
                record_id,
                parent_id,
            } => {
                match movement.execute(params![
                    position,
                    event.event_id,
                    record_id,
                    parent_id,
                    event.recorded_at.as_millis()
                ]) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
            }
            kind => {
                let id = match kind.record_id() {
                    Some(id) => id,
                    None => return Err(invalid()),
                };
                match edit.execute(params![id, position, raw]) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
            }
        }
    }
    Ok(())
}

/// Staged blobs and source UTF-8 strings share the same short-lived borrow.
pub(super) fn bytes<'a>(row: &'a Row<'_>, index: usize) -> Result<&'a [u8], Error> {
    let value = match row.get_ref(index) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match value {
        ValueRef::Text(raw) | ValueRef::Blob(raw) => Ok(raw),
        _ => Err(invalid()),
    }
}

/// Avoid reflecting raw log text or paths through errors.
pub(super) fn invalid() -> Error {
    Error::datashape(
        "invalid_event",
        "event bytes and their indexed fields disagree",
    )
}
