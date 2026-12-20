//! Validate parent moves against the live projection without loading a whole tree.
use crate::{domain::id::RecordId, error::SillokError};
use rusqlite::Connection;

/// Bound an ancestor walk even if the database already contains a cycle.
const MAX_DEPTH: i64 = 10_000;

/// Walks up from `candidate`; true when it reaches `record`.
pub(crate) fn is_self_or_descendant(
    conn: &Connection,
    record: RecordId,
    candidate: RecordId,
) -> Result<bool, SillokError> {
    // Traverse IDs only. The depth ceiling also terminates corrupt cycles outside this branch.
    let mut statement = match conn.prepare_cached(
        "WITH RECURSIVE path(node,depth) AS (
        SELECT ?1,1 UNION ALL
        SELECT record_parent_record_id,depth+1 FROM path JOIN record ON record_id=node
        WHERE depth<?3 AND record_parent_record_id IS NOT NULL
    ) SELECT EXISTS(SELECT 1 FROM path WHERE node=?2 OR depth>=?3)",
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let blocked = match statement
        .query_row(rusqlite::params![candidate, record, MAX_DEPTH], |row| {
            row.get(0)
        }) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(blocked)
}
