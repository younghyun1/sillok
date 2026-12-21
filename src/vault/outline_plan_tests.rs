//! A new profile has no index statistics. Even the first outline read must seek by parent.
use super::{Error, Outline, Pane, Query, Ref, Vault, branch_query, count_query};
use crate::vault::work_fixtures::{fixture, save};
use jiff::Timestamp;
use rusqlite::{ToSql, params_from_iter};
use sillok_core::{client::Mutation, outline::Branch};
use uuid::Uuid;

/// An index on archive alone is still a SEARCH in the plan. Check both bound columns.
fn indexed(
    vault: &Vault,
    sql: String,
    args: impl IntoIterator<Item = impl ToSql>,
) -> Result<(), Error> {
    let mut stmt = match vault.conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let plan = match stmt.query_map(params_from_iter(args), |row| row.get::<_, String>(3)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let rows: Vec<String> = match plan.collect() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(
        rows.iter()
            .any(|line| line.contains("item_parent_idx (item_archive_id=? AND item_parent_id=?)")),
        "{rows:?}"
    );
    Ok(())
}

#[test]
fn both_counts_and_child_pages_seek_on_the_pair_before_analyze() -> Result<(), Error> {
    let (_dir, mut vault, _) = match fixture() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let key = Ref {
        archive: vault.personal(),
        item: Uuid::now_v7(),
    };
    let now = Timestamp::UNIX_EPOCH;
    let edit = Mutation {
        id: Uuid::now_v7(),
        change: save(key.item, None, None, "A"),
    };
    if let Err(error) = vault.commit(key.archive, vec![edit], now) {
        return Err(error);
    }
    let mut query = Query::today(jiff::civil::date(2026, 12, 21), "UTC".into());
    query.pane = Pane::All;
    let page = match vault.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(page.items.len(), 1);
    let outline = Outline {
        preview: false,
        expanded: vec![Branch { key, number: 1 }],
    };
    for pane in [Pane::Today, Pane::All, Pane::History] {
        query.pane = pane;
        for category in [None, Some(Uuid::now_v7())] {
            query.category = category;
            let date = query.date.to_string();
            let (sql, args) = count_query(&query, &page.items, &vault.account, &date);
            if let Err(error) = indexed(&vault, sql, args) {
                return Err(error);
            }
            let (sql, args) = match branch_query(&vault, &query, &outline) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if let Err(error) = indexed(&vault, sql, args) {
                return Err(error);
            }
        }
    }
    Ok(())
}
