//! Indexed activity on a civil day, independent of the open task page.
//! The compact Today rail and the paged journal apply the same visibility rules.

use super::{
    completed,
    profile::Vault,
    report::Span,
    selection::{Selection, id},
    visible::Slice,
};
use crate::error::SillokError as Error;
use jiff::Timestamp;
use rusqlite::{Connection, params_from_iter};
use sillok_core::{
    Error as Domain,
    client::{Activity, Cursor, Pane, Query, Ref, Tick},
    schedule::clock::millis,
};
use std::collections::BTreeSet;
use uuid::Uuid;

/// Install the total day ordering and the inspector's independent sequence index.
pub(super) fn install(conn: &Connection) -> Result<(), Error> {
    match conn.execute_batch(include_str!("../../migrations/vault/0004/activity.sql")) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Count and read exactly the same authorized, non-isolated operations.
pub(super) fn filtered(vault: &Vault, query: &Query, span: &Span) -> Result<Selection, Error> {
    let mut select = match Selection::filters(
        &vault.conn,
        query,
        vault.account,
        vault.personal,
        " FROM ledger INDEXED BY ledger_activity_idx CROSS JOIN item ON item_archive_id=ledger_archive_id AND item_id=ledger_item_id",
        super::selection::Projection::Keys,
    ) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    select.sql.push_str(
        " AND ledger_item_id IS NOT NULL AND ledger_activity_ms>=? AND ledger_activity_ms<? AND NOT EXISTS(
        SELECT 1 FROM isolated JOIN archive a ON a.archive_id=isolated_archive_id
        WHERE isolated_archive_id=ledger_archive_id AND isolated_operation_id=ledger_id AND a.archive_kind='shared')"
    );
    let first = millis(span.from);
    let end = millis(span.until);
    select.args.extend([first.into(), end.into()]);
    Ok(select)
}

/// Place the limit after all filters, including current membership and unpublished proposals.
pub(super) fn select(
    vault: &Vault,
    query: &Query,
    span: &Span,
    limit: u16,
    after: Option<Cursor>,
) -> Result<Selection, Error> {
    let mut select = match filtered(vault, query, span) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if query.pane == Pane::Journal
        && let Some(cursor) = after
    {
        let Cursor::Activity {
            at,
            operation,
            archive,
        } = cursor
        else {
            return Err(Domain::Invalid("activity cursor").into());
        };
        if !(millis(span.from)..millis(span.until)).contains(&at) {
            return Err(Domain::Invalid("activity cursor date").into());
        }
        select
            .sql
            .push_str(" AND (ledger_activity_ms,ledger_id,ledger_archive_id)<(?,?,?)");
        select.args.extend([at.into(), id(operation), id(archive)]);
    }
    select.sql.push_str(
        " ORDER BY ledger_activity_ms DESC,ledger_id DESC,ledger_archive_id DESC LIMIT ?",
    );
    select.args.push((i64::from(limit) + 1).into());
    select.sql=format!(
        "SELECT item_archive_id,item_id,ledger_activity_ms,ledger_label,substr(item_title,1,128),item_version,
        item_status='completed',{},{},ledger_id,ledger_author_id,ledger_conflict{}",
        completed::BEFORE, completed::AFTER, select.sql
    );
    Ok(select)
}

/// Use a one-row lookahead. Neither a page of edits to one item nor an equal timestamp can skip a change.
pub(super) fn read(
    vault: &Vault,
    query: &Query,
    span: &Span,
    after: Option<Cursor>,
) -> Result<Slice, Error> {
    let journal = query.pane == Pane::Journal;
    let limit = if journal { query.limit } else { 256 };
    let select = match select(vault, query, span, limit, after) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut stmt = match vault.conn.prepare_cached(&select.sql) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let rows = match stmt.query_map(params_from_iter(&select.args), |row| {
        <(
            Uuid,
            Uuid,
            i64,
            String,
            String,
            Uuid,
            bool,
            bool,
            Option<bool>,
            Uuid,
            Uuid,
            bool,
        )>::try_from(row)
    }) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut result = Slice::default();
    let mut previous = None;
    let mut finished_items = BTreeSet::new();
    for (idx, row) in rows.enumerate() {
        let (
            archive,
            item,
            at,
            action,
            title,
            version,
            closed,
            before,
            after,
            operation,
            author,
            conflict,
        ) = match row {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if idx == usize::from(limit) {
            if journal {
                result.next = previous;
            } else {
                result.condensed = true;
            }
            break;
        }
        let when = match Timestamp::from_millisecond(at) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let key = Ref { archive, item };
        let (caption, candidate) = completed::caption(&action, before, after);
        // On Today the latest still-effective completion wins. Day history shows every transition.
        let finished =
            (!journal && candidate && (action == "Done" || (closed && finished_items.insert(key))))
                .then_some(version);
        let activity = journal.then_some(Activity {
            operation,
            version,
            author,
            conflict,
        });
        result.timeline.push(Tick {
            key,
            finished,
            when,
            activity,
            label: format!("{caption} · {title}"),
            can_undo: false,
            planned: None,
        });
        previous = Some(Cursor::Activity {
            at,
            operation,
            archive,
        });
    }
    Ok(result)
}

/// Reserve room for the newest actual activity even on dense reminder days.
pub(super) fn merge(timeline: &mut Vec<Tick>, recent: Vec<Tick>) -> bool {
    let room = 512_usize.saturating_sub(recent.len());
    let condensed = timeline.len() > room;
    timeline.truncate(room);
    timeline.extend(recent);
    condensed
}
