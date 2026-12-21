//! Today's tree elevates the whole branch to its earliest open deadline. Timed reminders have
//! independent occurrences and stay at the top level even when the task parent is collapsed.
use super::selection::{CATEGORY, Projection, Selection, id};
use crate::error::SillokError as Error;
use rusqlite::{Connection, types::Value};
use sillok_core::{
    client::{Card, Query},
    outline::{Branch, Outline},
};
use uuid::Uuid;

/// The first three parents show at most 24 children. Explicit collapse never retriggers this.
pub(super) fn preview(roots: &[Card], counts: &[u32]) -> Outline {
    let expanded = roots
        .iter()
        .zip(counts)
        .filter(|(card, n)| !card.scheduled && !card.trashed && **n > 0)
        .take(3)
        .map(|(card, _)| Branch {
            key: card.key,
            number: 1,
        })
        .collect();
    Outline {
        expanded,
        preview: false,
    }
}

/// Start with active index entries. Only a key, its parent and one of four priorities travel
/// up the tree. UNION coalesces common paths and bounds repeated edges at four rows per task.
/// Excluded parents break a path, the same rule used to promote a child to a root.
pub(super) fn paths<'a>(query: &'a Query, account: &'a Uuid) -> (String, Vec<&'a Uuid>) {
    let mut sql = String::from(
        "WITH RECURSIVE day(cutoff) AS (VALUES(?)),
         paths(scope_id,task_id,parent_id,priority) AS (
          SELECT item_archive_id,item_id,CASE WHEN item_lane<>0 THEN item_parent_id END,
            CASE WHEN item_lane=0 THEN 0 WHEN item_lane=2 THEN 3 WHEN item_due<cutoff THEN 1 ELSE 2 END
          FROM day CROSS JOIN member
          CROSS JOIN archive ON archive_id=member_archive_id AND archive_epoch=member_epoch
          CROSS JOIN item INDEXED BY item_scope_today_idx ON item_archive_id=archive_id
          WHERE member_account_id=? AND item_reason IS NULL AND item_status<>'completed'
            AND (item_lane<>1 OR item_due<=cutoff)",
    );
    let mut args = vec![account];
    if let Some(id) = &query.archive {
        sql.push_str(" AND item_archive_id=?");
        args.push(id);
    }
    let mut within_category = |sql: &mut String| {
        if let Some(id) = &query.category {
            sql.push_str(" AND ");
            sql.push_str(CATEGORY);
            args.push(id);
        }
    };
    within_category(&mut sql);
    sql.push_str(
        " UNION
          SELECT item_archive_id,item_id,item_parent_id,priority
          FROM paths CROSS JOIN day
          CROSS JOIN item ON item_archive_id=scope_id AND item_id=parent_id
          WHERE item_reason IS NULL AND item_lane>0 AND (item_lane=2 OR item_due<=cutoff)",
    );
    within_category(&mut sql);
    sql.push_str(
        ") SELECT scope_id,task_id,min(priority) AS day_rank FROM paths GROUP BY scope_id,task_id",
    );
    (sql, args)
}

/// A promoted root is a single page entry regardless of how many branches are open.
pub(super) fn roots(
    conn: &Connection,
    query: &Query,
    account: Uuid,
    personal: Uuid,
    projection: Projection,
) -> Result<Selection, Error> {
    let mut selection = match select(conn, query, account, personal, projection, None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    super::outline::roots(&mut selection, query);
    Ok(selection)
}

/// Keep the usual authorization checks on hydrated rows. In the branch query the parent
/// index narrows the candidate children before matching them against the day's keys.
pub(super) fn select(
    conn: &Connection,
    query: &Query,
    account: Uuid,
    personal: Uuid,
    projection: Projection,
    siblings: Option<&str>,
) -> Result<Selection, Error> {
    let (keys, args) = paths(query, &account);
    let join = " ON item_archive_id=scope_id AND item_id=task_id";
    let source = match siblings {
        None => format!(" FROM ({keys}) AS eligible CROSS JOIN item{join}"),
        Some(source) => format!("{source} CROSS JOIN ({keys}) AS eligible{join}"),
    };
    let mut selection =
        match Selection::filters(conn, query, account, personal, &source, projection) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
    let date = Value::Text(query.date.to_string());
    selection.args.splice(
        ..0,
        std::iter::once(date).chain(args.into_iter().copied().map(id)),
    );
    selection.agenda = true;
    if siblings.is_some() {
        selection.sql.push_str(" AND item_lane>0");
    }
    Ok(selection)
}
