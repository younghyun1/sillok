//! Resumable v3 table copy. Each encrypted commit advances either the high
//! key of the current table or the table number atomically. No OFFSET scans.

use super::{
    attestation::changed,
    conversion::TABLES,
    migration::{Journal, Observer, Progress},
};
use crate::{error::SillokError as Error, storage::sqlite::schema};
use rusqlite::{
    Connection, Rows, params, params_from_iter,
    types::{Value, ValueRef},
};

const BATCH_ROWS: usize = 4096;
const BATCH_BYTES: usize = 4 * 1024 * 1024;

/// Establish the copy identity before publishing the first checkpoint.
pub(super) fn prepare(conn: &Connection, journal: &Journal) -> Result<(), Error> {
    match schema::create(conn) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match conn.execute_batch(
        "CREATE TABLE migration (
           migration_profile_id BLOB PRIMARY KEY CHECK(length(migration_profile_id)=16),
           migration_source BLOB NOT NULL CHECK(length(migration_source)=32),
           migration_step INTEGER NOT NULL DEFAULT 0 CHECK(migration_step>=0)
         ) STRICT, WITHOUT ROWID;",
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute(
        "INSERT INTO migration(migration_profile_id,migration_source) VALUES(?,?)",
        params![journal.header.profile, journal.source],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Resume only the same frozen generation. Parents are not sorted before
/// children. Defer the full foreign key check to the end of this private copy.
pub(super) fn resume(
    old: &Connection,
    target: &mut Connection,
    journal: &Journal,
    watch: &mut Observer<'_>,
) -> Result<(), Error> {
    let step = match target.query_row(
        "SELECT migration_step FROM migration WHERE migration_profile_id=? AND migration_source=?",
        params![journal.header.profile, journal.source],
        |r| r.get::<_, u32>(0),
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if step as usize > TABLES.len() {
        return Err(changed());
    }
    match target.pragma_update(None, "foreign_keys", false) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    for (index, (table, order, columns)) in TABLES.into_iter().enumerate().skip(step as usize) {
        let cursor = match cursor(target, table, order) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let condition = if cursor.is_empty() {
            String::new()
        } else {
            format!("WHERE ({order}) > ({})", slots(cursor.len()))
        };
        let mut source = match old.prepare(&format!(
            "SELECT {columns} FROM {table} {condition} ORDER BY {order}"
        )) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let count = source.column_count();
        let mut rows = match source.query(params_from_iter(&cursor)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let insert = format!("INSERT INTO {table}({columns}) VALUES({})", slots(count));
        loop {
            let tx = match target.transaction() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let (finished, copied) = match slice(&mut rows, &tx, &insert, count) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if finished {
                match tx.execute("UPDATE migration SET migration_step=?", [index as i64 + 1]) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
            }
            match tx.commit() {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            match watch(Progress::Copied {
                table,
                rows: copied,
            }) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            if finished {
                break;
            }
        }
    }
    match target.pragma_update(None, "foreign_keys", true) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Use the last committed primary key, including both parts of a record tag.
fn cursor(target: &Connection, table: &str, order: &str) -> Result<Vec<Value>, Error> {
    let keys = order.split(',').collect::<Vec<_>>();
    let descending = keys.join(" DESC,");
    let mut stmt = match target.prepare(&format!(
        "SELECT {order} FROM {table} ORDER BY {descending} DESC LIMIT 1"
    )) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match stmt.query([]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let next = match rows.next() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut cursor = Vec::with_capacity(keys.len());
    if let Some(row) = next {
        for index in 0..keys.len() {
            let value = match row.get(index) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            cursor.push(value);
        }
    }
    Ok(cursor)
}

/// A single SQLite row may cross the byte limit. Both connections independently
/// limit row sizes. Bind borrowed text and blobs without per-row allocations.
fn slice(
    rows: &mut Rows<'_>,
    target: &Connection,
    sql: &str,
    count: usize,
) -> Result<(bool, usize), Error> {
    let mut insert = match target.prepare_cached(sql) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut used = 0;
    let mut copied = 0;
    while copied < BATCH_ROWS && used < BATCH_BYTES {
        let next = match rows.next() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let row = match next {
            Some(row) => row,
            None => return Ok((true, copied)),
        };
        let mut storage = [ValueRef::Null; 16];
        let values = match storage.get_mut(..count) {
            Some(values) => values,
            None => {
                return Err(Error::datashape(
                    "migration_layout",
                    "unexpected column count",
                ));
            }
        };
        for (index, slot) in values.iter_mut().enumerate() {
            let value = match row.get_ref(index) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            used += match value {
                ValueRef::Text(bytes) | ValueRef::Blob(bytes) => bytes.len(),
                _ => 8,
            };
            *slot = value;
        }
        match insert.execute(params_from_iter(values.iter())) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        copied += 1;
    }
    Ok((false, copied))
}

/// Only static schema columns supply the placeholder count.
fn slots(count: usize) -> String {
    std::iter::repeat_n("?", count)
        .collect::<Vec<_>>()
        .join(",")
}
