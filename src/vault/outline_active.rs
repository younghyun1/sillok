//! Reach completed parents from unfinished descendants without visiting every archived project.
use super::{CATEGORY, Query, Uuid};

/// The uncorrelated set contains archive-local parent keys only. The partial calendar index
/// seeds it with live work. Every open parent is already a seed, so only finished parents
/// need a further ascent. UNION coalesces siblings and terminates even on repeated edges.
pub(super) fn predicate<'a>(
    sql: &mut String,
    query: &'a Query,
    account: &'a Uuid,
    mut bind: impl FnMut(&'a Uuid),
) {
    sql.push_str(
        " AND (item_status<>'completed' OR (item_archive_id,item_id) IN (
        WITH RECURSIVE needed(ancestor_archive,ancestor_item) AS (
          SELECT item_archive_id,item_parent_id FROM member
          CROSS JOIN archive ON archive_id=member_archive_id AND archive_epoch=member_epoch
          CROSS JOIN item INDEXED BY item_scope_today_idx ON item_archive_id=archive_id
          WHERE member_account_id=? AND item_reason IS NULL AND item_status<>'completed'
          AND item_parent_id IS NOT NULL",
    );
    bind(account);
    if let Some(archive) = &query.archive {
        sql.push_str(" AND item_archive_id=?");
        bind(archive);
    }
    if let Some(category) = &query.category {
        sql.push_str(" AND ");
        sql.push_str(CATEGORY);
        bind(category);
    }
    sql.push_str(
        " UNION SELECT item_archive_id,item_parent_id FROM needed
          CROSS JOIN item ON item_archive_id=ancestor_archive AND item_id=ancestor_item
          WHERE item_status='completed' AND item_reason IS NULL AND item_parent_id IS NOT NULL",
    );
    // An excluded category or a tombstone breaks the path. Its visible children
    // become roots, so a different completed ancestor must not acquire a phantom child.
    if let Some(category) = &query.category {
        sql.push_str(" AND ");
        sql.push_str(CATEGORY);
        bind(category);
    }
    sql.push_str(") SELECT ancestor_archive,ancestor_item FROM needed))");
}
