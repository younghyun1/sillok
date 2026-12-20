//! A small LIMIT must stop the index traversal, including before ANALYZE has run.
use super::{page::COLUMNS, selection::Selection, work_fixtures::fixture};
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
    let cursor = Cursor {
        lane: 0,
        updated: 1,
        key: Ref {
            archive: v.work,
            item: Uuid::from_u128(1),
        },
    };
    for pane in [
        Pane::Today,
        Pane::Upcoming,
        Pane::Inbox,
        Pane::All,
        Pane::Search,
    ] {
        query.pane = pane;
        if pane == Pane::Search {
            query.text = "노트".into();
        }
        for after in [None, Some(cursor)] {
            let select = match Selection::new(&v.conn, &query, v.account, v.personal, after, 16) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let mut stmt = match v
                .conn
                .prepare(&format!("EXPLAIN QUERY PLAN {COLUMNS}{}", select.sql))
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
            for row in rows {
                let detail = match row {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                assert!(
                    !detail.contains("TEMP B-TREE FOR ORDER BY"),
                    "{pane:?}: {detail}"
                );
            }
        }
    }
    Ok(())
}
