//! Read queries over the projection.

use std::collections::{HashMap, HashSet};

use rusqlite::{ToSql, types::ValueRef};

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

/// Longest parent chain walked when adding ancestors for context.
const MAX_ANCESTOR_DEPTH: i64 = 64;

/// Filters for `query` and the listing commands.
#[derive(Debug, Clone, Default)]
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

    /// Walk visible descendants by index. UNION deduplicates IDs, including a malformed cycle.
    pub fn subtree(&self, root: Record) -> Result<Vec<Record>, SillokError> {
        let mut children = match records::load(
            &self.conn,
            "WHERE r.record_id IN (
            WITH RECURSIVE branch(node) AS (
                SELECT ?1 UNION
                SELECT record_id FROM branch JOIN record ON record_parent_record_id=node
                WHERE record_status!='retracted'
            ) SELECT node FROM branch WHERE node<>?1
        ) ORDER BY r.record_created_at_ms,r.record_id",
            &[&root.id],
        ) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        children.insert(0, root);
        Ok(children)
    }

    /// Resolve all missing parent chains for a bounded batch. A retracted ancestor ends its branch.
    pub fn with_ancestors(&self, mut found: Vec<Record>) -> Result<Vec<Record>, SillokError> {
        let mut present: HashSet<RecordId> = found.iter().map(|r| r.id).collect();
        let mut wanted: Vec<_> = found
            .iter()
            .filter_map(|r| r.parent)
            .filter(|p| !present.contains(p))
            .collect();
        wanted.sort_unstable();
        wanted.dedup();
        for batch in wanted.chunks(500) {
            let mut args: Vec<&dyn ToSql> = batch.iter().map(|id| id as &dyn ToSql).collect();
            args.push(&MAX_ANCESTOR_DEPTH);
            let sql = format!(
                "WHERE r.record_id IN (
                WITH RECURSIVE ancestors(node,parent,depth) AS (
                    SELECT record_id,record_parent_record_id,1 FROM record
                    WHERE record_id IN ({}) AND record_status!='retracted'
                    UNION
                    SELECT record_id,record_parent_record_id,depth+1
                    FROM ancestors JOIN record ON record_id=parent
                    WHERE depth<? AND record_status!='retracted'
                ) SELECT node FROM ancestors
            )",
                records::placeholders(batch.len())
            );
            let ancestors = match records::load(&self.conn, &sql, &args) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            found.extend(ancestors.into_iter().filter(|r| present.insert(r.id)));
        }
        Ok(found)
    }

    /// Records with events in `[start, end)` plus their ancestors, and the
    /// activity labels of the touched ones.
    pub fn day(
        &self,
        start: Timestamp,
        end: Timestamp,
    ) -> Result<(Vec<Record>, Activity), SillokError> {
        let activity = match events::activity(&self.conn, start, end) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let ids: Vec<RecordId> = activity.keys().copied().collect();
        let touched = match records::fetch_many(&self.conn, &ids) {
            Ok(value) => value
                .into_iter()
                .filter(|record| record.status != RecordStatus::Retracted)
                .collect(),
            Err(error) => return Err(error),
        };
        match self.with_ancestors(touched) {
            Ok(all) => Ok((all, activity)),
            Err(error) => Err(error),
        }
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
