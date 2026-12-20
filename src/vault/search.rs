//! Bounded literal substring search. Values in predicates never become SQL syntax.
use super::selection::Selection;
use crate::error::SillokError as Error;
use rusqlite::{Connection, functions::FunctionFlags as Flag, types::ValueRef};
use sillok_core::{
    Error as Domain,
    client::{Query, SearchArea},
};
use unicode_normalization::UnicodeNormalization;

/// Fold only when needed. Preserve accent distinctions and match canonically equivalent names.
pub(super) fn normalize(text: &str) -> String {
    text.chars().flat_map(char::to_lowercase).nfc().collect()
}

/// Only top-level queries can invoke this function. No extension loading or schema privileges.
pub(super) fn register(conn: &Connection) -> Result<(), Error> {
    let flags = Flag::SQLITE_UTF8 | Flag::SQLITE_DETERMINISTIC | Flag::SQLITE_DIRECTONLY;
    match conn.create_scalar_function("sillok_lower", 1, flags, |ctx| match ctx.get_raw(0) {
        ValueRef::Text(bytes) => match std::str::from_utf8(bytes) {
            Ok(value) => Ok(Some(normalize(value))),
            Err(error) => Err(error.into()),
        },
        _ => Ok(None),
    }) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.create_scalar_function("sillok_terms", 1, flags, |ctx| match ctx.get_raw(0) {
        ValueRef::Text(bytes) => match std::str::from_utf8(bytes) {
            Ok(value) => Ok(Some(terms(value))),
            Err(error) => Err(error.into()),
        },
        _ => Ok(None),
    }) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Preserve matches for both the native ASCII lower() path and the NFC
/// Unicode path. A combining mark can otherwise absorb the last ASCII letter.
fn terms(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    let lower: String = text.chars().flat_map(char::to_lowercase).collect();
    if unicode_normalization::is_nfc(&lower) {
        return lower;
    }
    let mut combined: String = lower.nfc().collect();
    combined.push('\n');
    combined.push_str(&lower);
    combined
}

/// A named parameter reuses one binding even inside report queries with preceding positional bindings.
pub(super) fn apply(selection: &mut Selection, query: &Query) -> Result<(), Error> {
    let term = query.text.trim();
    if term.is_empty() {
        return Ok(());
    }
    if query.text.len() > 512 || term.contains('\0') {
        return Err(Domain::Invalid("search term").into());
    }
    let fold = if term.is_ascii() {
        "lower"
    } else {
        "sillok_lower"
    };
    selection.args.push(normalize(term).into());
    let sql = &mut selection.sql;
    sql.push_str(" AND (");
    literal(sql, fold, "item_title");
    sql.push_str(" OR EXISTS(SELECT 1 FROM item_tag WHERE item_tag_archive_id=item_archive_id AND item_tag_item_id=item_id AND ");
    literal(sql, fold, "item_tag_name");
    sql.push_str(") OR EXISTS(SELECT 1 FROM item_category JOIN category ON category_archive_id=item_category_archive_id
        AND category_id=item_category_category_id WHERE item_category_archive_id=item_archive_id AND item_category_item_id=item_id AND ");
    literal(sql, fold, "category_name");
    sql.push(')');
    if query.area != SearchArea::Summary {
        for column in ["item_note", "item_purpose"] {
            sql.push_str(" OR ");
            literal(sql, fold, column);
        }
    }
    if query.area == SearchArea::History {
        // Search user-authored fields only. Never match an identifier, workstation path or serialized field name.
        sql.push_str(" OR EXISTS(SELECT 1 FROM ledger AS history
            LEFT JOIN event AS original ON original.event_id=history.ledger_legacy_id,
            json_tree(coalesce(original.event_json,cast(history.ledger_body AS TEXT))) AS entry
            WHERE history.ledger_archive_id=item_archive_id AND history.ledger_item_id=item_id
            AND history.ledger_conflict=0 AND entry.type='text'
            AND (entry.key IN ('title','text','note','purpose','reason') OR entry.path LIKE '%.tags')
            AND ");
        literal(sql, fold, "entry.atom");
        sql.push(')');
    }
    sql.push(')');
    Ok(())
}

/// All column names and function names are static strings from this module.
fn literal(sql: &mut String, fold: &'static str, column: &'static str) {
    sql.push_str("instr(");
    sql.push_str(fold);
    sql.push('(');
    sql.push_str(column);
    sql.push_str("),:sillok_term)");
}
