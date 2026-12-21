//! Page top-level tasks in the normal index order. Only disclosed branches contribute child rows.
use super::{
    card,
    page::COLUMNS,
    profile::Vault,
    range,
    selection::{CATEGORY, Projection, Selection, id},
};
use crate::error::SillokError as Error;
use rusqlite::{
    params_from_iter,
    types::{Value, ValueRef},
};
use sillok_core::{
    client::{Card, Pane, Query, Ref},
    outline::{CHILDREN, Node, Outline},
    paging::Pagination,
};
use std::collections::BTreeMap;
use uuid::Uuid;

#[path = "outline_active.rs"]
mod active;

/// Unfiltered All tasks and its tree show the same unfinished work and its ancestor paths.
pub(super) fn unfinished(selection: &mut Selection, query: &Query, account: &Uuid) {
    active::predicate(&mut selection.sql, query, account, |key| {
        selection.args.push(id(*key))
    });
}

/// Promote matching children when their parent is deleted or outside this category.
/// A tombstone cannot own a branch, even when History still displays the tombstone itself.
pub(super) fn roots(selection: &mut Selection, query: &Query) {
    selection.sql.push_str(
        " AND (item_parent_id IS NULL OR NOT EXISTS (SELECT 1 FROM item AS parent
          WHERE parent.item_archive_id=item.item_archive_id AND parent.item_id=item.item_parent_id
          AND parent.item_reason IS NULL",
    );
    if let Some(category) = query.category {
        selection.and(CATEGORY, id(category));
    }
    selection.sql.push_str("))");
}

/// Rank just the children of the requested parents. Use narrow keys until after the page cut,
/// so even a single large objective only materializes one screen of titles and reminder state.
fn branch_query(
    vault: &Vault,
    query: &Query,
    outline: &Outline,
) -> Result<(String, impl Iterator<Item = Value>), Error> {
    let data = match serde_json::to_string(&outline.expanded) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut keys = match Selection::filters(
        &vault.conn,
        query,
        vault.account,
        vault.personal,
        // Before ANALYZE, SQLite can prefer an archive-wide primary key range per branch.
        " FROM opened CROSS JOIN item INDEXED BY item_parent_idx ON item_archive_id=a AND item_parent_id=p",
        Projection::Keys,
    ) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if query.pane == Pane::All {
        unfinished(&mut keys, query, &vault.account);
    }
    let cards = match Selection::filters(
        &vault.conn,
        query,
        vault.account,
        vault.personal,
        " FROM ranked CROSS JOIN item ON item_archive_id=a AND item_id=i",
        Projection::Cards,
    ) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    // Equal creation times are common in imported lists. The UUID breaks ties consistently.
    let sql = format!(
        "WITH opened(a,p,wanted) AS (
          SELECT unhex(json_extract(value,'$.key.archive'),'-'),unhex(json_extract(value,'$.key.item'),'-'),
                 json_extract(value,'$.number') FROM json_each(?)
         ), ranked AS (
          SELECT a,p,wanted,item_id AS i,row_number() OVER siblings AS seq,
                 count(*) OVER (siblings ROWS BETWEEN UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING) AS n
          {} WINDOW siblings AS (PARTITION BY a,p ORDER BY item_created_ms,item_id)
         ) {COLUMNS}{} AND (seq-1)/{CHILDREN}=min(wanted-1,(n-1)/{CHILDREN})
         ORDER BY a,p,seq",
         keys.sql, cards.sql
    );
    let args = std::iter::once(data.into())
        .chain(keys.args)
        .chain(cards.args);
    Ok((sql, args))
}

/// Hydrate only a requested page of siblings. The collapsed path skips the query entirely.
fn children(
    vault: &Vault,
    query: &Query,
    outline: &Outline,
) -> Result<BTreeMap<Ref, Vec<Card>>, Error> {
    let mut groups = BTreeMap::<Ref, Vec<Card>>::new();
    if outline.expanded.is_empty() {
        return Ok(groups);
    }
    let (sql, args) = match branch_query(vault, query, outline) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut statement = match vault.conn.prepare_cached(&sql) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match statement.query(params_from_iter(args)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    loop {
        let row = match rows.next() {
            Ok(Some(value)) => value,
            Ok(None) => break,
            Err(error) => return Err(error.into()),
        };
        let child = match card::decode(row, card::Parent::Attached) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if let Some(item) = child.parent {
            groups
                .entry(Ref {
                    archive: child.key.archive,
                    item,
                })
                .or_default()
                .push(child);
        }
    }
    Ok(groups)
}

/// Count direct children in one statement. The outer sort is bounded by the visible rows
/// even when a single objective has thousands of children.
fn count_query<'a>(
    query: &'a Query,
    cards: &'a [Card],
    account: &'a Uuid,
) -> (String, Vec<ValueRef<'a>>) {
    let (mut sql, mut args) = range::selected(cards);
    // An archive-only seek here would scan every task once per visible row.
    sql.push_str("SELECT (SELECT count(*) FROM item INDEXED BY item_parent_idx WHERE item_archive_id=a AND item_parent_id=i");
    if query.pane == Pane::All {
        sql.push_str(" AND item_reason IS NULL");
        active::predicate(&mut sql, query, account, |key| {
            args.push(ValueRef::Blob(key.as_bytes()))
        });
    }
    if let Some(category) = &query.category {
        sql.push_str(" AND ");
        sql.push_str(CATEGORY);
        args.push(ValueRef::Blob(category.as_bytes()));
    }
    sql.push_str(") FROM selected ORDER BY idx");
    (sql, args)
}

/// Preserve the caller's row order, including roots with no children.
fn counts(vault: &Vault, query: &Query, cards: &[Card]) -> Result<Vec<u32>, Error> {
    let (sql, args) = count_query(query, cards, &vault.account);
    let mut statement = match vault.conn.prepare_cached(&sql) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let rows = match statement.query_map(params_from_iter(args), |row| row.get::<_, u32>(0)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match rows.collect() {
        Ok(value) => Ok(value),
        Err(error) => Err(error.into()),
    }
}

/// Walk iteratively, consuming each group once. Stale expansions cannot inject a task into
/// another page or a different archive, even if the two archives reused a legacy item ID.
pub(super) fn attach(
    vault: &Vault,
    query: &Query,
    outline: &Outline,
    roots: Vec<Card>,
) -> Result<Vec<Card>, Error> {
    if roots.is_empty() {
        return Ok(roots);
    }
    let mut groups = match children(vault, query, outline) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut items = if groups.is_empty() {
        roots
    } else {
        let extra: usize = groups.values().map(Vec::len).sum();
        let mut ordered = Vec::with_capacity(roots.len() + extra);
        let mut stack: Vec<_> = roots
            .into_iter()
            .rev()
            .map(|row| (row, Node::default()))
            .collect();
        while let Some((mut row, node)) = stack.pop() {
            if !row.trashed
                && let Some(children) = groups.remove(&row.key)
            {
                // The first entry pushed is the last visible sibling. A later page
                // starts a new set of lines instead of leaving a dangling stem.
                stack.extend(
                    children
                        .into_iter()
                        .rev()
                        .enumerate()
                        .map(|(i, v)| (v, node.child(i > 0))),
                );
            }
            row.node = Some(node);
            ordered.push(row);
        }
        ordered
    };
    let totals = match counts(vault, query, &items) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if items.len() != totals.len() {
        return Err(sillok_core::Error::Reference.into());
    }
    for (row, children) in items.iter_mut().zip(totals) {
        let node = row.node.get_or_insert_default();
        if row.trashed || children == 0 {
            continue;
        }
        node.children = children;
        if let Some(branch) = outline.expanded.iter().find(|b| b.key == row.key) {
            node.page = Some(Pagination::new(children, CHILDREN, branch.number));
        }
    }
    Ok(items)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "outline_plan_tests.rs"]
mod plans;
