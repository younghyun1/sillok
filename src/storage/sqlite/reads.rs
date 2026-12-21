//! Read queries over the projection.

use std::collections::HashMap;

use rusqlite::{Connection, ToSql, types::ValueRef};

use crate::domain::event::context::Scope;
use crate::domain::event::envelope::Event;
use crate::domain::id::RecordId;
use crate::domain::record::{Record, RecordKind, RecordStatus};
use crate::domain::time::Timestamp;
use crate::error::SillokError;
use crate::storage::sqlite::open::Store;
use crate::storage::sqlite::recent::{scope_clause, scope_params};
use crate::storage::sqlite::{events, records};

/// Activity labels per touched record.
pub type Activity = HashMap<RecordId, Vec<&'static str>>;

/// Filters for `query` and the listing commands.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct RecordFilter {
    pub from: Option<Timestamp>,
    pub to: Option<Timestamp>,
    /// Every tag must be present.
    pub tags: Vec<String>,
    pub status: Option<RecordStatus>,
    pub kind: Option<RecordKind>,
    pub open_only: bool,
    /// Case-insensitive substring of the text.
    pub text: Option<String>,
    /// Optional body filter and exclusive boundary for descending creation order.
    pub body: Option<String>,
    pub before: Option<(i64, RecordId)>,
    /// Substring of the repository root, else working directory.
    pub context: Option<String>,
    /// Repository the creating event was recorded in.
    pub scope: Option<Scope>,
    /// Newest records kept; output is still oldest first.
    pub limit: usize,
}

impl Store<'_> {
    /// One record by id.
    pub fn record(&self, id: RecordId) -> Result<Option<Record>, SillokError> {
        records::fetch(&self.conn, id)
    }

    /// Events about one record, oldest first.
    pub fn record_events(&self, id: RecordId) -> Result<Vec<Event>, SillokError> {
        events::for_record(&self.conn, id)
    }

    /// Filtered records, newest `limit` kept, returned oldest first.
    pub fn query(&self, filter: &RecordFilter) -> Result<Vec<Record>, SillokError> {
        let mut clauses: Vec<String> = Vec::new();
        let mut args: Vec<ValueRef<'_>> = Vec::with_capacity(5 + filter.tags.len());
        match filter.status {
            Some(status) => bind(
                &mut clauses,
                &mut args,
                "r.record_status = #",
                ValueRef::Text(status.as_str().as_bytes()),
            ),
            None => clauses.push("r.record_status != 'retracted'".to_string()),
        }
        if filter.open_only {
            clauses.push("r.record_status IN ('open', 'active', 'blocked')".to_string());
        }
        if let Some(kind) = filter.kind {
            bind(
                &mut clauses,
                &mut args,
                "r.record_kind = #",
                ValueRef::Text(kind.as_str().as_bytes()),
            );
        }
        if let Some(from) = filter.from {
            bind(
                &mut clauses,
                &mut args,
                "r.record_created_at_ms >= #",
                ValueRef::Integer(from.as_millis()),
            );
        }
        if let Some(to) = filter.to {
            bind(
                &mut clauses,
                &mut args,
                "r.record_created_at_ms <= #",
                ValueRef::Integer(to.as_millis()),
            );
        }
        if let Some((millis, id)) = &filter.before {
            let next = args.len() + 1;
            clauses.push(format!(
                "(r.record_created_at_ms,r.record_id) < (?{next},?{})",
                next + 1
            ));
            args.extend([ValueRef::Integer(*millis), ValueRef::Blob(id.as_ref())]);
        }
        if let Some(body) = &filter.body {
            bind(
                &mut clauses,
                &mut args,
                "instr(lower(r.record_note),lower(#))>0",
                ValueRef::Text(body.as_bytes()),
            );
        }
        for tag in &filter.tags {
            bind(
                &mut clauses,
                &mut args,
                "EXISTS (SELECT 1 FROM record_tag t WHERE t.record_tag_record_id = r.record_id AND t.record_tag_text = #)",
                ValueRef::Text(tag.as_bytes()),
            );
        }
        if let Some(text) = &filter.text {
            bind(
                &mut clauses,
                &mut args,
                "instr(lower(r.record_text), lower(#)) > 0",
                ValueRef::Text(text.as_bytes()),
            );
        }
        if let Some(context) = &filter.context {
            bind(
                &mut clauses,
                &mut args,
                "instr(COALESCE(c.work_context_git_root, c.work_context_cwd, ''), #) > 0",
                ValueRef::Text(context.as_bytes()),
            );
        }
        if let Some(scope) = &filter.scope {
            clauses.push(scope_clause(args.len() + 1, scope));
            for value in scope_params(scope) {
                args.push(ValueRef::Text(value.as_bytes()));
            }
        }
        let limit = match i64::try_from(filter.limit) {
            Ok(value) => value,
            Err(_) => i64::MAX,
        };
        args.push(ValueRef::Integer(limit));
        let tail = format!(
            "WHERE {} ORDER BY r.record_created_at_ms DESC, r.record_id DESC LIMIT ?{}",
            clauses.join(" AND "),
            args.len()
        );
        let refs: Vec<&dyn ToSql> = args.iter().map(|value| value as &dyn ToSql).collect();
        match records::load(&self.conn, &tail, &refs) {
            Ok(mut found) => {
                found.reverse();
                Ok(found)
            }
            Err(error) => Err(error),
        }
    }

    /// Records by id, in no particular order.
    pub fn records(&self, ids: &[RecordId]) -> Result<Vec<Record>, SillokError> {
        records::fetch_many(&self.conn, ids)
    }

    /// Visible children of the given parents.
    pub fn children(&self, parents: &[RecordId]) -> Result<Vec<Record>, SillokError> {
        let mut out = Vec::new();
        for chunk in parents.chunks(500) {
            let args: Vec<&dyn ToSql> = chunk.iter().map(|id| id as &dyn ToSql).collect();
            let tail = format!(
                "WHERE r.record_parent_record_id IN ({}) AND r.record_status != 'retracted'",
                records::placeholders(chunk.len())
            );
            match records::load(&self.conn, &tail, &args) {
                Ok(mut found) => out.append(&mut found),
                Err(error) => return Err(error),
            }
        }
        Ok(out)
    }

    /// Keep event labels, records and tag batches in a common read snapshot. An enclosing
    /// transaction already guarantees this when a command runs on the owner connection.
    pub(super) fn snapshot<T>(
        &self,
        read: impl FnOnce(&Connection) -> Result<T, SillokError>,
    ) -> Result<T, SillokError> {
        if !self.conn.is_autocommit() {
            return read(&self.conn);
        }
        let tx = match self.conn.unchecked_transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let value = match read(&tx) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(value)
    }

    /// Include the selected root even when retracted. A hidden child stops that branch.
    /// UNION visits a given ID at most once. Display order is applied after tag expansion.
    pub fn subtree(&self, root: RecordId) -> Result<Vec<Record>, SillokError> {
        self.snapshot(|conn| {
            records::load(
                conn,
                "WHERE r.record_id IN (
                WITH RECURSIVE branch(node) AS (
                    SELECT record_id FROM record WHERE record_id=?1
                    UNION
                    SELECT record_id FROM branch JOIN record ON record_parent_record_id=node
                    WHERE record_status!='retracted'
                ) SELECT node FROM branch
            )",
                &[&root],
            )
        })
    }

    /// Find every visible ancestor without repeated loads. Deduplicate by ID alone so unrelated
    /// leaves share one traversal and malformed cycles terminate before rendering.
    pub fn day(
        &self,
        start: Timestamp,
        end: Timestamp,
    ) -> Result<(Vec<Record>, Activity), SillokError> {
        self.snapshot(|conn|{
            let activity=match super::activity::labels(conn,start,end,None) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if activity.is_empty(){return Ok((Vec::new(),activity));}
            let rows=match records::load(conn,
                "WHERE r.record_status!='retracted' AND r.record_id IN (
                    WITH RECURSIVE ancestors(node) AS (
                        SELECT event_record_id FROM event
                        WHERE event_occurred_at_ms>=?1 AND event_occurred_at_ms<?2 AND event_record_id IS NOT NULL
                        UNION
                        SELECT record_parent_record_id FROM ancestors JOIN record ON record_id=node
                        WHERE record_parent_record_id IS NOT NULL AND record_status!='retracted'
                    ) SELECT node FROM ancestors
                )",
                &[&start.as_millis(),&end.as_millis()]
            ) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            Ok((rows,activity))
        })
    }
}

/// Appends a clause whose `#` becomes the next numbered parameter.
fn bind<'a>(
    clauses: &mut Vec<String>,
    args: &mut Vec<ValueRef<'a>>,
    template: &str,
    value: ValueRef<'a>,
) {
    args.push(value);
    clauses.push(template.replace('#', &format!("?{}", args.len())));
}
