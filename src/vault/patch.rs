//! Select an entire small batch once, then reuse the ordinary version-checked event vocabulary.

use super::{archive, profile::Vault, selection::id};
use crate::error::SillokError as Error;
use jiff::Timestamp;
use rusqlite::{params_from_iter, types::Value};
use sillok_core::{
    Error as Domain,
    client::{Mutation, Patch, Target},
    task::{Change, Item},
};
use uuid::Uuid;

/// Reassert the JSON type after each scalar subquery. SQLite returns text across
/// this boundary, so an unmarked array would be encoded as a quoted string.
const SELECT:&str=") SELECT idx,json_object('id',lower(hex(item_id)),'kind',item_kind,'title',item_title,
    'purpose',item_purpose,'note',item_note,'status',item_status,'due',item_due,'icon',item_icon,'accent',item_accent,
    'parent',CASE WHEN item_parent_id IS NOT NULL THEN lower(hex(item_parent_id)) END,
    'tags',json((SELECT json_group_array(item_tag_name ORDER BY item_tag_name) FROM item_tag WHERE item_tag_archive_id=? AND item_tag_item_id=item_id)),
    'categories',json((SELECT json_group_array(lower(hex(item_category_category_id)) ORDER BY item_category_category_id)
        FROM item_category WHERE item_category_archive_id=? AND item_category_item_id=item_id)))
    FROM batch JOIN item ON item_archive_id=? AND item_id=target AND item_reason IS NULL ORDER BY idx";

impl Vault {
    /// Preserve unknown fields and observed versions when applying a single operation to many rows.
    pub fn patch(
        &mut self,
        archive: Uuid,
        targets: &[Target],
        action: Patch,
        now: Timestamp,
    ) -> Result<i64, Error> {
        if targets.is_empty() || targets.len() > 128 {
            return Err(Domain::Limit.into());
        }
        match archive::access(&self.conn, archive, self.account) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let mut sql = String::from("WITH batch(idx,target) AS (VALUES ");
        let mut args = Vec::with_capacity(targets.len() * 2 + 3);
        for (i, target) in targets.iter().enumerate() {
            if i != 0 {
                sql.push(',');
            }
            sql.push_str("(?,?)");
            args.extend([Value::Integer(i as i64), id(target.item)]);
        }
        args.extend([id(archive), id(archive), id(archive)]);
        sql.push_str(SELECT);
        let mut stmt = match self.conn.prepare_cached(&sql) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut rows = match stmt.query(params_from_iter(&args)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut edits = Vec::with_capacity(targets.len());
        loop {
            let next = match rows.next() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let row = match next {
                Some(row) => row,
                None => break,
            };
            let index: u32 = match row.get(0) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let target = match targets.get(index as usize) {
                Some(value) => value,
                None => return Err(Domain::Reference.into()),
            };
            let json: String = match row.get(1) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let mut item: Item = match serde_json::from_str(&json) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            match action {
                Patch::Status(status) => item.status = status,
                Patch::Due(date) => item.due = date,
                Patch::Move(parent) => item.parent = parent,
                Patch::Attach(id) => {
                    if !item.categories.contains(&id) {
                        item.categories.push(id);
                    }
                }
                Patch::Detach(id) => item.categories.retain(|old| *old != id),
            }
            edits.push(Mutation {
                id: target.id,
                change: Change::Save {
                    base: Some(target.base),
                    item: Box::new(item),
                },
            });
        }
        drop(rows);
        drop(stmt);
        if edits.len() != targets.len() {
            return Err(Domain::Conflict.into());
        }
        self.commit(archive, edits, now)
    }
}
