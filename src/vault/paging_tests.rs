//! A small LIMIT must stop the index traversal, including before ANALYZE has run.
use super::{
    page::{COLUMNS, PARENT_TITLE},
    selection::Selection,
    work_fixtures::fixture,
};
use crate::error::SillokError as Error;
use rusqlite::params_from_iter;
use sillok_core::client::{Cursor, Pane, Query, Ref};
use uuid::Uuid;

/// Exercise the actual SQL on a new encrypted profile. A sort here scales with the
/// entire authorized archive, even if only one card gets sent to the client.
#[test]
fn chronological_and_agenda_pages_do_not_sort_the_whole_profile() -> Result<(), Error> {
    let (_dir, v, _) = match fixture() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut query = Query::today(jiff::civil::date(2026, 12, 20), "America/Denver".into());
    let cursor = Cursor::Item {
        lane: 0,
        updated: 1,
        key: Ref {
            archive: v.work,
            item: Uuid::from_u128(1),
        },
    };
    for (pane, tree) in [
        (Pane::Today, false),
        (Pane::Upcoming, false),
        (Pane::Inbox, false),
        (Pane::All, false),
        (Pane::All, true),
        (Pane::History, true),
        (Pane::Search, false),
    ] {
        query.pane = pane;
        query.outline = tree.then(Default::default);
        if pane == Pane::Search {
            query.text = "노트".into();
        }
        for after in [None, Some(cursor)] {
            let select = match Selection::new(&v.conn, &query, v.account, v.personal, after, 16) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let mut stmt = match v.conn.prepare(&format!(
                "EXPLAIN QUERY PLAN {COLUMNS}{PARENT_TITLE}{}",
                select.sql
            )) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let rows = match stmt.query_map(params_from_iter(&select.args), |row| {
                row.get::<_, String>(3)
            }) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            for row in rows {
                let detail = match row {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                assert!(
                    !detail.contains("TEMP B-TREE FOR ORDER BY")
                        && !detail.starts_with("SCAN parent")
                        && !detail.starts_with("SCAN p "),
                    "{pane:?}: {detail}"
                );
            }
        }
    }
    Ok(())
}

/// The only profile changes are derived indexes and the in-transaction migration marker.
#[test]
fn upgrade_and_seek_by_activity_without_sorting_the_day() -> Result<(), Error> {
    use super::{accelerators, journal, report::Span, work_fixtures::save};
    use sillok_core::client::Mutation;

    let (_dir, mut vault, _session) = match fixture() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let profile = vault.profile();
    let mut query = Query::today(jiff::civil::date(2026, 11, 1), "America/Denver".into());
    query.pane = Pane::Journal;
    let span = match Span::new(&query, 1) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match vault.commit(
        vault.personal(),
        vec![Mutation {
            id: Uuid::from_u128(1),
            change: save(Uuid::now_v7(), None, None, "A"),
        }],
        span.from,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let body = "SELECT ledger_body FROM ledger WHERE ledger_id=?1";
    let event = Uuid::from_u128(1);
    let original = match vault
        .conn
        .query_row(body, [event], |row| row.get::<_, Vec<u8>>(0))
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match vault.conn.execute_batch("DROP INDEX ledger_history_idx;
        DROP INDEX ledger_activity_idx;
        CREATE INDEX ledger_activity_idx ON ledger(ledger_activity_ms DESC,ledger_id DESC) WHERE ledger_item_id IS NOT NULL;
        UPDATE store_meta SET store_meta_value='7' WHERE store_meta_key='vault_revision';") {
        Ok(())=>{}
        Err(error)=>return Err(error.into()),
    }
    match accelerators::open(&mut vault.conn, profile) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match accelerators::open(&mut vault.conn, profile) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let saved = match vault
        .conn
        .query_row(body, [event], |row| row.get::<_, Vec<u8>>(0))
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(saved, original);
    for after in [
        None,
        Some(Cursor::Activity {
            at: span.from.as_millisecond(),
            operation: event,
            archive: vault.personal(),
        }),
    ] {
        query.after = after;
        let select = match journal::select(&vault, &query, &span, 16, query.after) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut stmt = match vault
            .conn
            .prepare(&format!("EXPLAIN QUERY PLAN {}", select.sql))
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let rows = match stmt.query_map(params_from_iter(&select.args), |row| {
            row.get::<_, String>(3)
        }) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut seek = false;
        for row in rows {
            let detail = match row {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            assert!(!detail.contains("TEMP B-TREE FOR ORDER BY"), "{detail}");
            seek |= detail.contains("SEARCH ledger USING INDEX ledger_activity_idx");
        }
        assert!(seek);
    }
    Ok(())
}

/// A direct jump over tied keys, with a shrinking result and identical IDs in two archives.
#[test]
fn numbers_follow_the_filtered_selection_after_a_mutation() -> Result<(), Error> {
    use sillok_core::{
        client::Mutation,
        paging::Pagination,
        task::{Change, Item},
    };
    let (_dir, mut vault, _) = match fixture() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let now = jiff::Timestamp::now();
    let personal = vault.personal();
    for archive in [personal, vault.work()] {
        let rows = (1..=35)
            .map(|n| Mutation {
                id: Uuid::now_v7(),
                change: Change::Save {
                    base: None,
                    item: Box::new(Item {
                        id: Uuid::from_u128(n),
                        title: format!("{} {n}", if n % 2 == 0 { "Indigo" } else { "Red" }),
                        ..Item::default()
                    }),
                },
            })
            .collect();
        match vault.commit(archive, rows, now) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let mut query = Query::today(jiff::civil::date(2026, 12, 20), "UTC".into());
    query.pane = Pane::Search;
    query.limit = 16;
    query.text = "Indigo".into();
    query.number = Some(2);
    let direct = match vault.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(direct.pagination, Some(Pagination::new(34, 16, 2)));
    assert_eq!(direct.items.len(), 16);
    query.after = direct.next;
    assert!(vault.page(&query, now).is_err());
    query.after = None;
    query.archive = Some(personal);
    let last = match vault.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let [row] = last.items.as_slice() else {
        return Err(sillok_core::Error::Reference.into());
    };
    assert_eq!(row.key.archive, personal);
    let mutation = Mutation {
        id: Uuid::now_v7(),
        change: Change::Trash {
            item: row.key.item,
            base: row.version,
            reason: "done".to_owned(),
        },
    };
    match vault.commit(personal, vec![mutation], now) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let clamped = match vault.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(clamped.pagination, Some(Pagination::new(16, 16, 1)));
    assert_eq!(clamped.items.len(), 16);
    assert!(clamped.next.is_none());
    query.number = Some(0);
    assert!(vault.page(&query, now).is_err());
    query.number = Some(9);
    query.text = "There is no such title".into();
    let empty = match vault.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(empty.pagination, Some(Pagination::new(0, 16, 1)));
    assert!(empty.items.is_empty());
    Ok(())
}
