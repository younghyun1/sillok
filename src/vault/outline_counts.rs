//! One parent-index lookup per displayed row in a single bounded query.
use super::{CATEGORY, Card, Error, Pane, Query, Uuid, Vault, active, outline_day};
use crate::vault::range;
use rusqlite::{params_from_iter, types::ValueRef};

/// Count direct children in one statement. The outer sort is bounded by the visible rows
/// even when a single objective has thousands of children.
pub(super) fn count_query<'a>(
    query: &'a Query,
    cards: &'a [Card],
    account: &'a Uuid,
    date: &'a str,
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
    if query.pane == Pane::Today {
        let (paths, bindings) = outline_day::paths(query, account);
        sql.push_str(
            " AND item_lane>0 AND (item_archive_id,item_id) IN (SELECT scope_id,task_id FROM (",
        );
        sql.push_str(&paths);
        sql.push_str("))");
        args.push(ValueRef::Text(date.as_bytes()));
        args.extend(
            bindings
                .into_iter()
                .map(|key| ValueRef::Blob(key.as_bytes())),
        );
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
pub(super) fn counts(vault: &Vault, query: &Query, cards: &[Card]) -> Result<Vec<u32>, Error> {
    let date = query.date.to_string();
    let (sql, args) = count_query(query, cards, &vault.account, &date);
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
