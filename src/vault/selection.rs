//! Compile the closed predicate vocabulary to parameterized, keyset-paged queries.

use super::{archive, group, items, ledger};
use crate::error::SillokError as Error;
use rusqlite::{Connection, OptionalExtension, params, types::Value};
use sillok_core::{
    Error as Domain,
    client::{Cursor, Pane, Query, Ref},
    task::Change,
    view::{Frequency, Predicate, View},
};
use uuid::Uuid;

/// SQL fragments come from this module only. Names, terms, times and IDs are always bound values.
pub(crate) struct Selection {
    pub sql: String,
    pub args: Vec<Value>,
}

// Drive the cursor from the ordered item or schedule index. With ordinary inner
// joins SQLite can start at member and sort every authorized item before LIMIT.
// CROSS JOIN with ON fixes the loop order while preserving the membership filter.
const JOINS:&str=" CROSS JOIN archive ON archive_id=item_archive_id
    CROSS JOIN member ON member_archive_id=archive_id AND member_epoch=archive_epoch AND member_account_id=?
    LEFT JOIN schedule ON schedule_archive_id=item_archive_id AND schedule_item_id=item_id AND schedule_current=1
    LEFT JOIN preference ON preference_archive_id=item_archive_id AND preference_item_id=item_id
    LEFT JOIN muted ON muted_archive_id=item_archive_id AND muted_item_id=item_id WHERE 1";

/// The category traversal is scoped even if another archive uses an identical UUID.
const CATEGORY:&str="EXISTS(SELECT 1 FROM item_category WHERE item_category_archive_id=item_archive_id AND item_category_item_id=item_id
    AND item_category_category_id IN (WITH RECURSIVE children(node) AS (SELECT ? UNION ALL SELECT category_id FROM category JOIN children
        ON category_parent_id=node AND category_archive_id=item_archive_id) SELECT node FROM children))";

/// SQLite uses the standard sixteen byte UUID representation for every composite join.
pub(crate) fn id(value: Uuid) -> Value {
    Value::Blob(value.as_bytes().to_vec())
}

impl Selection {
    /// Bind all archive, text, collection and saved predicates before applying paging.
    pub fn new(
        conn: &Connection,
        query: &Query,
        account: Uuid,
        personal: Uuid,
        after: Option<Cursor>,
        limit: u16,
    ) -> Result<Self, Error> {
        if !(1..=128).contains(&limit) || query.text.len() > 512 {
            return Err(Domain::Limit.into());
        }
        let mut sel = match Self::filters(conn, query, account, personal, " FROM item") {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match super::shortlist::narrow(conn, query, &mut sel) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if matches!(after, Some(Cursor::Activity { .. })) || query.pane == Pane::Journal {
            return Err(Domain::Invalid("task page cursor").into());
        }
        match query.pane {
            Pane::Inbox => sel
                .sql
                .push_str(" AND item_status<>'completed' AND item_lane=2"),
            Pane::Today => sel.and(
                "item_status<>'completed' AND (item_lane<>1 OR item_due<=?)",
                query.date.to_string().into(),
            ),
            Pane::Upcoming => sel.and(
                "item_status<>'completed' AND (item_lane=0 OR item_due>?)",
                query.date.to_string().into(),
            ),
            Pane::All => sel.sql.push_str(" AND item_status<>'completed'"),
            _ => {}
        }
        // Inbox has one constant lane. Use the exact index expression to let
        // SQLite stop at the limit instead of sorting the full backlog.
        if matches!(query.pane, Pane::Today | Pane::Upcoming | Pane::Inbox) {
            if query.pane == Pane::Upcoming {
                sel.sql.push_str(" AND item_lane<2");
            }
            if let Some(Cursor::Item { lane, updated, key }) = after {
                if lane > 2 {
                    return Err(Domain::Invalid("page section").into());
                }
                sel.sql.push_str(
                    " AND (item_lane,-item_updated_ms,item_archive_id,item_id)>(?,-?,?,?)",
                );
                sel.args.extend([
                    i64::from(lane).into(),
                    updated.into(),
                    id(key.archive),
                    id(key.item),
                ]);
            }
            sel.sql
                .push_str(" ORDER BY item_lane,-item_updated_ms,item_archive_id,item_id LIMIT ?");
        } else {
            if let Some(Cursor::Item { updated, key, .. }) = after {
                sel.and("item_updated_ms<=?", updated.into());
                sel.sql
                    .push_str(" AND (item_updated_ms<? OR (item_archive_id,item_id)>(?,?))");
                sel.args
                    .extend([updated.into(), id(key.archive), id(key.item)]);
            }
            sel.sql
                .push_str(" ORDER BY item_updated_ms DESC,item_archive_id,item_id LIMIT ?");
        }
        sel.args.push((i64::from(limit) + 1).into());
        Ok(sel)
    }

    /// Share the same access and saved filters with the day rail, including completed activity.
    pub(super) fn filters(
        conn: &Connection,
        query: &Query,
        account: Uuid,
        personal: Uuid,
        source: &'static str,
    ) -> Result<Self, Error> {
        let mut sel = Self {
            sql: format!("{source}{JOINS}"),
            args: vec![id(account)],
        };
        if let Some(value) = query.archive {
            match archive::access(conn, value, account) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            sel.and("item_archive_id=?", id(value));
        }
        if let Some(key) = query.only {
            match archive::access(conn, key.archive, account) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            sel.and("item_archive_id=?", id(key.archive));
            sel.and("item_id=?", id(key.item));
        }
        if let Some(parent) = query.parent {
            sel.and("item_archive_id=?", id(parent.archive));
            sel.and("item_parent_id=?", id(parent.item));
        }
        if let Some(category) = query.category {
            sel.and(CATEGORY, id(category));
        }
        if let Some(key) = query.view {
            let view = match load(conn, key, account) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if key.archive != personal {
                sel.and("item_archive_id=?", id(key.archive));
            }
            sel.group(key.archive, &view.all, " AND ", false);
            sel.group(key.archive, &view.any, " OR ", false);
            sel.group(key.archive, &view.exclude, " OR ", true);
        }
        match super::search::apply(&mut sel, query) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match query.pane {
            Pane::Trash => sel.sql.push_str(" AND item_reason IS NOT NULL"),
            Pane::History | Pane::Journal | Pane::Insights => {}
            _ => sel.sql.push_str(" AND item_reason IS NULL"),
        }
        Ok(sel)
    }

    /// Add a bound conjunct.
    fn and(&mut self, sql: &str, value: Value) {
        self.sql.push_str(" AND ");
        self.sql.push_str(sql);
        self.args.push(value);
    }

    /// Exclusions use two-valued semantics even on nullable fields.
    fn group(&mut self, scope: Uuid, predicates: &[Predicate], separator: &str, negative: bool) {
        if predicates.is_empty() {
            return;
        }
        self.sql.push_str(if negative {
            " AND NOT coalesce(("
        } else {
            " AND coalesce(("
        });
        for (index, predicate) in predicates.iter().enumerate() {
            if index > 0 {
                self.sql.push_str(separator);
            }
            // A synced UUID can legitimately exist in two archives. Scope
            // category and parent references even in a private combined view.
            let scoped = matches!(predicate, Predicate::Category(_) | Predicate::Parent(_));
            if scoped {
                self.sql.push_str("(item_archive_id=? AND ");
                self.args.push(id(scope));
            }
            let (sql, value) = match predicate {
                Predicate::Archive(value) => ("item_archive_id=?", id(*value)),
                Predicate::Category(value) => (CATEGORY, id(*value)),
                Predicate::Parent(value) => ("item_parent_id=?", id(*value)),
                Predicate::Tag(value) => (
                    "EXISTS(SELECT 1 FROM item_tag WHERE item_tag_archive_id=item_archive_id AND item_tag_item_id=item_id AND item_tag_name=?)",
                    value.to_owned().into(),
                ),
                Predicate::Status(value) => {
                    ("item_status=?", items::status(*value).to_owned().into())
                }
                Predicate::Repository(value) => ("item_repository=?", value.to_owned().into()),
                Predicate::Kind(value) => ("item_kind=?", items::kind(*value).to_owned().into()),
                Predicate::Frequency(value) => {
                    ("schedule_frequency=?", label(*value).to_owned().into())
                }
                Predicate::Recurring => ("schedule_frequency<>?", String::from("once").into()),
                Predicate::Due { from, through } => {
                    self.args.push(from.to_string().into());
                    ("item_due BETWEEN ? AND ?", through.to_string().into())
                }
            };
            self.sql.push_str(sql);
            self.args.push(value);
            if scoped {
                self.sql.push(')');
            }
        }
        self.sql.push_str("),0)");
    }
}

/// The projection stores the canonical frequency labels.
fn label(frequency: Frequency) -> &'static str {
    match frequency {
        Frequency::Once => "once",
        Frequency::Daily => "daily",
        Frequency::Weekly => "weekly",
        Frequency::Monthly => "monthly",
        Frequency::Yearly => "yearly",
        Frequency::After => "after",
        Frequency::Elapsed => "interval",
        Frequency::Hourly => "local",
        Frequency::Goal => "goal",
    }
}

/// Validate references at read time as a category may have been removed since the filter was saved.
fn load(conn: &Connection, key: Ref, account: Uuid) -> Result<View, Error> {
    match archive::access(conn, key.archive, account) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let version=match conn.query_row("SELECT saved_view_version FROM saved_view WHERE saved_view_archive_id=?1 AND saved_view_id=?2",
        params![key.archive,key.item],|r|r.get::<_,Uuid>(0)).optional() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let version = match version {
        Some(id) => id,
        None => return Err(Domain::Reference.into()),
    };
    let event = match ledger::event(conn, key.archive, version) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let view = match event.change {
        Change::Filter { view, .. } => view,
        _ => return Err(Domain::Reference.into()),
    };
    match group::validate_view(conn, key.archive, &view, true) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(view)
}
