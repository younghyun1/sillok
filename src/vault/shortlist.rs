//! Narrow selective literal searches without changing the matching semantics.
use super::{
    search,
    selection::{Selection, id},
};
use crate::error::SillokError as Error;
use rusqlite::{Connection, params};
use sillok_core::client::{Query, SearchArea};
use uuid::Uuid;

/// FTS5's detail=none accepts individual trigrams. Quote each as a literal
/// and cap the intersection. Longer needles still use exact substring checks.
fn expression(term: &str) -> Option<String> {
    let chars: Vec<_> = term.chars().collect();
    if chars.len() < 3 {
        return None;
    }
    let mut out = String::new();
    for i in 0..(chars.len() - 2).min(8) {
        if i > 0 {
            out.push_str(" AND ");
        }
        out.push('"');
        for ch in &chars[i..i + 3] {
            if *ch == '"' {
                out.push('"');
            }
            out.push(*ch);
        }
        out.push('"');
    }
    Some(out)
}

/// Use a selective lookup only when it is cheaper than a short ordered
/// scan. Mutable categories use their reverse index. Recent edits and
/// historical postings are harmless supersets filtered by Selection.
pub(super) fn narrow(
    conn: &Connection,
    query: &Query,
    selection: &mut Selection,
) -> Result<(), Error> {
    let term = query.text.trim();
    if term.len() < 3 || query.area == SearchArea::History || query.only.is_some() {
        return Ok(());
    }
    let folded = search::normalize(term);
    let grams = match expression(&folded) {
        Some(value) => value,
        None => return Ok(()),
    };
    let active = match conn.query_row("SELECT search_budget_active FROM search_budget", [], |r| {
        r.get::<_, bool>(0)
    }) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !active {
        return Ok(());
    }
    let fold = if term.is_ascii() {
        "lower"
    } else {
        "sillok_lower"
    };
    let sql = format!("SELECT ledger_archive_id,ledger_item_id FROM search_term(?1)
        CROSS JOIN ledger ON ledger_sequence=search_term.rowid
        UNION ALL SELECT search_delta_archive_id,search_delta_item_id FROM search_delta
        UNION ALL SELECT item_category_archive_id,item_category_item_id FROM category
            CROSS JOIN item_category ON item_category_archive_id=category_archive_id AND item_category_category_id=category_id
            WHERE instr({fold}(category_name),?2)
        LIMIT 257");
    let mut stmt = match conn.prepare_cached(&sql) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let rows = match stmt.query_map(params![grams, folded], |r| <(Uuid, Uuid)>::try_from(r)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut values = Vec::new();
    for row in rows {
        let (archive, item) = match row {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if values.len() == 512 {
            return Ok(());
        }
        values.push(id(archive));
        values.push(id(item));
    }
    if values.is_empty() {
        selection.sql.push_str(" AND 0");
        return Ok(());
    }
    let placeholders = "(?,?),".repeat(values.len() / 2);
    let source = format!(
        " FROM (SELECT DISTINCT column1 AS a,column2 AS i FROM (VALUES {})) AS found
        CROSS JOIN item ON item_archive_id=found.a AND item_id=found.i",
        placeholders.trim_end_matches(',')
    );
    // Only Selection::new uses this source. Timeline and statistics queries
    // start from their own ordered ranges and retain the literal predicate.
    if !selection.sql.starts_with(" FROM item ") {
        return Ok(());
    }
    selection.sql.replace_range(.." FROM item".len(), &source);
    values.append(&mut selection.args);
    selection.args = values;
    Ok(())
}
