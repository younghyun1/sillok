//! Bounded, authorized history, categories and saved view definitions.

use super::{archive, ledger, profile::Vault};
use crate::error::SillokError as Error;
use rusqlite::params;
use sillok_core::{
    Error as Domain,
    client::{Catalog, Entry, Ref},
    paging::Pagination,
    task::{Category, Change, Label},
};
use uuid::Uuid;

const LEDGER: &str = " FROM ledger WHERE ledger_archive_id=?1 AND ledger_item_id=?2
    AND NOT EXISTS(SELECT 1 FROM isolated JOIN archive a ON a.archive_id=isolated_archive_id
        WHERE isolated_archive_id=ledger_archive_id AND isolated_operation_id=ledger_id AND a.archive_kind='shared')";

pub(crate) struct ActivityPage {
    pub pagination: Pagination,
    pub rows: Vec<(i64, Entry)>,
}

impl Vault {
    /// Count the same authorized rows as the journal, including repeated edits to one item.
    pub(crate) fn history_page(
        &self,
        key: Ref,
        number: u32,
        limit: u16,
    ) -> Result<ActivityPage, Error> {
        if !(1..=128).contains(&limit) || number == 0 {
            return Err(Domain::Limit.into());
        }
        match archive::access(&self.conn, key.archive, self.account) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let mut count = match self
            .conn
            .prepare_cached(&format!("SELECT count(*){LEDGER}"))
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let total = match count.query_row(params![key.archive, key.item], |row| row.get(0)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        drop(count);
        let pagination = Pagination::new(total, limit, number);
        let skip = (pagination.number - 1) * u32::from(limit);
        match self.history_rows(key, i64::MAX, limit, skip) {
            Ok(rows) => Ok(ActivityPage { pagination, rows }),
            Err(error) => Err(error),
        }
    }

    /// Return the newest 128 changes before an optional monotonic local sequence.
    pub fn history(&self, key: Ref, before: Option<i64>) -> Result<Vec<(i64, Entry)>, Error> {
        self.history_slice(key, before, 128)
    }

    /// An explicit page may include one extra change to prove that another page exists.
    pub(crate) fn history_slice(
        &self,
        key: Ref,
        before: Option<i64>,
        limit: u16,
    ) -> Result<Vec<(i64, Entry)>, Error> {
        if !(1..=129).contains(&limit) {
            return Err(Domain::Limit.into());
        }
        match archive::access(&self.conn, key.archive, self.account) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let upper = match before {
            Some(value) if value <= 1 => return Ok(Vec::new()),
            Some(value) => value - 1,
            None => i64::MAX,
        };
        self.history_rows(key, upper, limit, 0)
    }

    fn history_rows(
        &self,
        key: Ref,
        upper: i64,
        limit: u16,
        skip: u32,
    ) -> Result<Vec<(i64, Entry)>, Error> {
        // Both imported and native labels are verified on replay. Never hydrate a
        // potentially multi-megabyte event just to display its action and time.
        let mut stmt = match self.conn.prepare_cached(&format!("SELECT ledger_sequence,ledger_id,ledger_author_id,ledger_recorded_ms,ledger_label,ledger_conflict{LEDGER}
            AND ledger_sequence<=?3 ORDER BY ledger_sequence DESC LIMIT ?4 OFFSET ?5")) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let rows = match stmt.query_map(params![key.archive, key.item, upper, limit, skip], |row| {
            <(i64, Uuid, Uuid, i64, String, bool)>::try_from(row)
        }) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut entries = Vec::new();
        for row in rows {
            let (sequence, id, author, ms, mut label, conflict) = match row {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let at = match jiff::Timestamp::from_millisecond(ms) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if let Some(name) = super::completed::work_label(&label) {
                label.replace_range(.., name);
            }
            entries.push((
                sequence,
                Entry {
                    id,
                    author,
                    at,
                    label,
                    conflict,
                },
            ));
        }
        Ok(entries)
    }

    /// A list editor requests its own archive or the authorized combined catalog.
    pub fn catalog(&self, scope: Option<Uuid>) -> Result<Catalog, Error> {
        let mut stmt=match self.conn.prepare_cached("SELECT category_archive_id,category_id,category_version,category_name,category_icon,category_accent,category_parent_id,category_position
            FROM category JOIN archive ON archive_id=category_archive_id JOIN member ON member_archive_id=archive_id AND member_epoch=archive_epoch
            WHERE member_account_id=?1 AND (?2 IS NULL OR archive_id=?2) ORDER BY category_position,category_name,category_id LIMIT 513") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut rows = match stmt.query(params![self.account, scope]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut groups = Vec::new();
        loop {
            let next = match rows.next() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let r = match next {
                Some(row) => row,
                None => break,
            };
            if groups.len() >= 512 {
                return Err(Domain::Limit.into());
            }
            let archive = match r.get(0) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let id = match r.get(1) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let version = match r.get(2) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let text: String = match r.get(3) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let name = match Label::try_new(text) {
                Ok(value) => value,
                Err(_) => return Err(Domain::Invalid("category name").into()),
            };
            let icon = match r.get(4) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let accent = match r.get(5) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let parent = match r.get(6) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let position = match r.get(7) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            groups.push((
                archive,
                version,
                Category {
                    id,
                    name,
                    icon,
                    accent,
                    parent,
                    position,
                },
            ));
        }
        drop(rows);
        drop(stmt);
        let mut stmt=match self.conn.prepare_cached("SELECT ledger_body FROM saved_view JOIN ledger ON ledger_archive_id=saved_view_archive_id AND ledger_id=saved_view_version
            JOIN archive ON archive_id=ledger_archive_id JOIN member ON member_archive_id=archive_id AND member_epoch=archive_epoch
            WHERE member_account_id=?1 AND (?2 IS NULL OR archive_id=?2) ORDER BY saved_view_position,saved_view_id LIMIT 129") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut rows = match stmt.query(params![self.account, scope]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut views = Vec::new();
        loop {
            let next = match rows.next() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let r = match next {
                Some(row) => row,
                None => break,
            };
            if views.len() >= 128 {
                return Err(Domain::Limit.into());
            }
            let bytes: Vec<u8> = match r.get(0) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let event = match ledger::decode(&bytes) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            match event.change {
                Change::Filter { view, .. } => views.push((event.archive, event.id, view)),
                _ => return Err(Domain::Reference.into()),
            }
        }
        Ok(Catalog { groups, views })
    }
}
