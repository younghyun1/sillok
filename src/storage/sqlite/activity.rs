//! Page day activity by last touch, expanding only the selected records and their parent chains.
use super::{open::Store, reads::Activity, records};
use crate::{
    domain::{event::kind::EventKind, id::RecordId, record::Record, time::Timestamp},
    error::SillokError,
};
use rusqlite::{Connection, ToSql, params};
use std::collections::HashMap;

/// Context-only ancestors never consume space in the page or advance its boundary.
#[derive(Default)]
pub(crate) struct DayPage {
    pub records: Vec<Record>,
    pub activity: Activity,
    pub next: Option<(i64, RecordId)>,
}

impl Store<'_> {
    /// Select, hydrate and label against the same read snapshot, even with a concurrent writer.
    pub(crate) fn day_page(
        &self,
        start: Timestamp,
        end: Timestamp,
        size: usize,
        before: Option<(i64, RecordId)>,
    ) -> Result<DayPage, SillokError> {
        self.snapshot(|conn| select(conn, start, end, size, before))
    }
}

/// A single narrow group query yields one sort key per record, even after repeated edits.
fn select(
    conn: &Connection,
    start: Timestamp,
    end: Timestamp,
    size: usize,
    before: Option<(i64, RecordId)>,
) -> Result<DayPage, SillokError> {
    if !(1..=128).contains(&size) {
        return Err(SillokError::invalid(
            "invalid_page_size",
            "expected 1 to 128 matches",
        ));
    }
    let mut select=match conn.prepare_cached(
                "SELECT event_record_id,max(event_occurred_at_ms) AS touched
                 FROM event JOIN record ON record_id=event_record_id
                 WHERE event_occurred_at_ms>=?1 AND event_occurred_at_ms<?2 AND record_status!='retracted'
                 GROUP BY event_record_id HAVING ?3 IS NULL OR (touched,event_record_id)<(?3,?4)
                 ORDER BY touched DESC,event_record_id DESC LIMIT ?5"
            ){
                Ok(stmt)=>stmt,
                Err(error)=>return Err(error.into()),
            };
    let rows = match select.query_map(
        params![
            start.as_millis(),
            end.as_millis(),
            before.map(|b| b.0),
            before.map(|b| b.1),
            size as i64 + 1
        ],
        |row| <(RecordId, i64)>::try_from(row),
    ) {
        Ok(rows) => rows,
        Err(error) => return Err(error.into()),
    };
    let mut ids = Vec::with_capacity(size);
    let mut boundary = None;
    let mut next = None;
    for row in rows {
        let (id, at) = match row {
            Ok(pair) => pair,
            Err(error) => return Err(error.into()),
        };
        if ids.len() == size {
            next = boundary;
            break;
        }
        ids.push(id);
        boundary = Some((at, id));
    }
    drop(select);
    if ids.is_empty() {
        return Ok(DayPage::default());
    }
    let markers = records::placeholders(ids.len());
    let args = ids.iter().map(|id| id as &dyn ToSql).collect::<Vec<_>>();
    let tail = format!(
        "WHERE r.record_status!='retracted' AND r.record_id IN (
                WITH RECURSIVE ancestors(node) AS (
                   SELECT record_id FROM record WHERE record_id IN ({markers})
                   UNION
                   SELECT record_parent_record_id FROM ancestors JOIN record ON record_id=node
                   WHERE record_parent_record_id IS NOT NULL AND record_status!='retracted'
                ) SELECT node FROM ancestors
            )"
    );
    let records = match records::load(conn, &tail, &args) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match labels(conn, start, end, Some(&ids)) {
        Ok(activity) => Ok(DayPage {
            records,
            activity,
            next,
        }),
        Err(error) => Err(error),
    }
}

/// Activity labels per record for events occurring in `[start, end)`.
pub(super) fn labels(
    conn: &Connection,
    start: Timestamp,
    end: Timestamp,
    selected: Option<&[RecordId]>,
) -> Result<HashMap<RecordId, Vec<&'static str>>, SillokError> {
    // Stream a narrow ordered projection. CASE avoids decoding large payloads for non-amendments.
    const BASE:&str="SELECT event_record_id, event_kind, CASE WHEN event_kind='record_amended'
                THEN json_extract(event_json,'$.kind.status') IS 'completed' ELSE 0 END
         FROM event
         WHERE event_occurred_at_ms >= ?1 AND event_occurred_at_ms < ?2 AND event_record_id IS NOT NULL";
    let (from, to) = (start.as_millis(), end.as_millis());
    let mut args: Vec<&dyn ToSql> = vec![&from, &to];
    let mut sql = BASE.to_owned();
    if let Some(ids) = selected {
        sql.push_str(&format!(
            " AND event_record_id IN ({})",
            records::placeholders(ids.len())
        ));
        args.extend(ids.iter().map(|id| id as &dyn ToSql));
    }
    sql.push_str(" ORDER BY event_occurred_at_ms, event_seq");
    let mut statement = match conn.prepare_cached(&sql) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match statement.query(args.as_slice()) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut labels: HashMap<RecordId, Vec<&'static str>> = HashMap::new();
    loop {
        let row = match rows.next() {
            Ok(Some(row)) => row,
            Ok(None) => break,
            Err(error) => return Err(error.into()),
        };
        let id = match row.get::<_, RecordId>(0) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let kind = match row.get_ref(1) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let name = match kind.as_str() {
            Ok(name) => name,
            Err(_) => {
                return Err(SillokError::datashape(
                    "invalid_datashape",
                    "invalid event kind",
                ));
            }
        };
        let completed = match row.get::<_, bool>(2) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let label = EventKind::stored_activity(name, completed);
        let entry = labels.entry(id).or_default();
        if !entry.contains(&label) {
            entry.push(label);
        }
    }
    Ok(labels)
}
