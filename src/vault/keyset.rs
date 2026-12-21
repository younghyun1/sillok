//! One ordering for cursor reads and absolute page boundaries.
use super::selection::{Selection, id};
use crate::error::SillokError as Error;
use sillok_core::{
    Error as Domain,
    client::{Cursor, Pane},
};

impl Selection {
    /// The tree's priority includes deadlines of descendants, without editing the task date.
    pub(super) fn lane(&self) -> &'static str {
        if self.agenda { "day_rank" } else { "item_lane" }
    }

    /// Keep seek order identical for direct jumps and adjacent-page reads.
    pub(super) fn order(
        &mut self,
        pane: Pane,
        after: Option<Cursor>,
        rows: u16,
    ) -> Result<(), Error> {
        if !(1..=129).contains(&rows) || matches!(after, Some(Cursor::Activity { .. })) {
            return Err(Domain::Invalid("task page cursor").into());
        }
        let sel = self;
        // Inbox has one constant lane. Use the exact index expression to let
        // SQLite stop at the limit instead of sorting the full backlog.
        if matches!(pane, Pane::Today | Pane::Upcoming | Pane::Inbox) {
            let rank = sel.lane();
            if let Some(Cursor::Item { lane, updated, key }) = after {
                let last = if sel.agenda { 3 } else { 2 };
                if lane > last {
                    return Err(Domain::Invalid("page section").into());
                }
                sel.sql.push_str(&format!(
                    " AND ({rank},-item_updated_ms,item_archive_id,item_id)>(?,-?,?,?)",
                ));
                sel.args.extend([
                    i64::from(lane).into(),
                    updated.into(),
                    id(key.archive),
                    id(key.item),
                ]);
            }
            sel.sql.push_str(&format!(
                " ORDER BY {rank},-item_updated_ms,item_archive_id,item_id LIMIT ?"
            ));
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
        sel.args.push(i64::from(rows).into());
        Ok(())
    }
}
