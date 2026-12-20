//! A bounded shortlist for literal search. The canonical matcher is authoritative.
//! Immutable ledger positions provide dense row IDs without another UUID map.
use super::search;
use crate::error::SillokError as Error;
use rusqlite::{Connection, params};

/// Leave at least four MiB of the 128 MiB budget for metadata and the
/// short delta. The browser has a smaller limit for its entire image.
const PAGES: i64 = if cfg!(target_arch = "wasm32") {
    256
} else {
    124 * 256
};

const INSERT: &str = "INSERT OR REPLACE INTO search_term(rowid,search_term_text)
    SELECT l.ledger_sequence,sillok_terms(item_title||char(10)||coalesce(item_purpose,'')||char(10)
    ||coalesce(item_note,'')||char(10)||coalesce((SELECT group_concat(item_tag_name,char(10))
        FROM item_tag WHERE item_tag_archive_id=item_archive_id AND item_tag_item_id=item_id),''))
    ";
const DOCUMENTS: &str = " FROM ledger l CROSS JOIN item ON item_archive_id=l.ledger_archive_id
    AND item_id=l.ledger_item_id AND item_version=l.ledger_id
    WHERE l.ledger_sequence>?1 AND l.ledger_sequence<=?2 ORDER BY l.ledger_sequence";
const DELTA: &str = " FROM search_delta CROSS JOIN item ON item_archive_id=search_delta_archive_id
    AND item_id=search_delta_item_id CROSS JOIN ledger l ON l.ledger_archive_id=item_archive_id
    AND l.ledger_id=item_version AND l.ledger_item_id=item_id";

/// Upgrade an existing encrypted profile in its migration transaction. A
/// fresh install populates the index once after importing the legacy rows.
pub(super) fn install(conn: &Connection) -> Result<(), Error> {
    match conn.execute_batch(include_str!("../../migrations/vault/0004/search.sql")) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let existing = match conn.query_row("SELECT EXISTS(SELECT 1 FROM profile)", [], |r| {
        r.get::<_, bool>(0)
    }) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if existing {
        match build(conn) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    super::journal::install(conn)
}

/// Count live pages only. The insert below is the sole writer between
/// readings, including any FTS merges. Never reclaim an estimated saving.
fn pages(conn: &Connection) -> Result<i64, Error> {
    let mut stmt = match conn.prepare_cached(
        "SELECT page_count-freelist_count FROM pragma_page_count,pragma_freelist_count",
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let count = match stmt.query_row([], |r| r.get(0)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(count)
}

/// Release the accelerator if the cap is reached. The ordered literal
/// path is always available and does not depend on partial coverage.
fn disable(conn: &Connection) -> Result<(), Error> {
    let sql = "UPDATE search_budget SET search_budget_active=0,search_budget_pages=0;
        DELETE FROM search_delta;
        INSERT INTO search_term(search_term) VALUES('delete-all');";
    match conn.execute_batch(sql) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// FTS5 buffers postings until the outer transaction commits. Opening a
/// savepoint forces its xSavepoint flush before measuring allocated pages.
fn published_pages(conn: &Connection) -> Result<i64, Error> {
    let sql = "SAVEPOINT search_size; RELEASE search_size;";
    match conn.execute_batch(sql) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    pages(conn)
}

/// Build in ledger order. Check coverage explicitly. An unusual legacy
/// projection without an exact ledger reference can still be searched.
pub(super) fn build(conn: &Connection) -> Result<(), Error> {
    match search::register(conn) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let mut fence = match conn.prepare("SELECT max(ledger_sequence) FROM (SELECT ledger_sequence FROM ledger WHERE ledger_sequence>?1 ORDER BY ledger_sequence LIMIT 2048)") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut populate = match conn.prepare(&format!("{INSERT}{DOCUMENTS}")) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let before = match pages(conn) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut after = 0i64;
    let mut total = 0i64;
    loop {
        let next = match fence.query_row([after], |r| r.get::<_, Option<i64>>(0)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let end = match next {
            Some(value) => value,
            None => break,
        };
        let n = match populate.execute(params![after, end]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        total += n as i64;
        after = end;
        let current = match published_pages(conn) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if current - before > PAGES {
            return disable(conn);
        }
    }
    drop(populate);
    let count = match conn.query_row("SELECT count(*) FROM item", [], |r| r.get::<_, i64>(0)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if total != count {
        return disable(conn);
    }
    let final_pages = match pages(conn) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match conn.execute(
        "UPDATE search_budget SET search_budget_active=1,search_budget_pages=?1",
        [(final_pages - before).max(0)],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Make at most one batched write per 32 operations. Pending rows participate
/// in every search until the same transaction publishes their index entries.
pub(super) fn flush(conn: &Connection) -> Result<(), Error> {
    let mut stmt = match conn.prepare_cached(
        "SELECT search_budget_pages, (SELECT count(*) FROM search_delta) FROM search_budget",
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (used, count) = match stmt.query_row([], |r| <(i64, i64)>::try_from(r)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if count == 0 {
        return Ok(());
    }
    let before = match pages(conn) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut add = match conn.prepare_cached(&format!("{INSERT}{DELTA}")) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let inserted = match add.execute([]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    drop(add);
    let current = match published_pages(conn) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let used = used + (current - before).max(0);
    if used > PAGES || inserted as i64 != count {
        return disable(conn);
    }
    match conn.execute("UPDATE search_budget SET search_budget_pages=?1", [used]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute("DELETE FROM search_delta", []) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
