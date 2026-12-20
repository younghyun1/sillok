//! One detailed item with the observed versions required for safe writes.

use super::{archive, ledger, profile::Vault};
use crate::error::SillokError as Error;
use rusqlite::{Connection, params};
use sillok_core::{
    Error as Domain,
    client::{Detail, Ref},
    task::{Change, Item, Kind, Reminder, Status},
};

impl Vault {
    /// Authorize on every lookup, including stale inspector references.
    pub fn detail(&self, key: Ref) -> Result<Detail, Error> {
        match archive::access(&self.conn, key.archive, self.account) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        load(&self.conn, key)
    }
}

/// Decode row scalars and then load the two bounded link sets.
pub(crate) fn load(conn: &Connection, key: Ref) -> Result<Detail, Error> {
    let mut stmt=match conn.prepare_cached("SELECT item_version,item_kind,item_title,item_purpose,item_note,item_status,item_parent_id,item_due,item_icon,item_accent,
        item_created_ms,item_updated_ms,item_reason,item_repository,schedule_revision,preference_version,muted_item_id IS NOT NULL,
        (SELECT count(*) FROM item c WHERE c.item_archive_id=?1 AND c.item_parent_id=?2 AND c.item_reason IS NULL)
        FROM item LEFT JOIN schedule ON schedule_archive_id=item_archive_id AND schedule_item_id=item_id AND schedule_current=1
        LEFT JOIN preference ON preference_archive_id=item_archive_id AND preference_item_id=item_id
        LEFT JOIN muted ON muted_archive_id=item_archive_id AND muted_item_id=item_id WHERE item_archive_id=?1 AND item_id=?2") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match stmt.query(params![key.archive, key.item]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let row = match rows.next() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let r = match row {
        Some(value) => value,
        None => return Err(Domain::Reference.into()),
    };
    let version = match r.get(0) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let kind: String = match r.get(1) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let kind = match kind.as_str() {
        "objective" => Kind::Objective,
        "task" => Kind::Task,
        _ => return Err(Domain::Invalid("record kind").into()),
    };
    let title = match r.get(2) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let purpose = match r.get(3) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let note = match r.get(4) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let status: String = match r.get(5) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let status = match status.as_str() {
        "open" => Status::Open,
        "active" => Status::Active,
        "blocked" => Status::Blocked,
        "completed" => Status::Completed,
        _ => return Err(Domain::Invalid("status").into()),
    };
    let parent = match r.get(6) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let date: Option<String> = match r.get(7) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let due = match parse_due(date.as_deref()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let icon = match r.get(8) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let accent = match r.get(9) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let created = match r.get(10) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let updated = match r.get(11) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let reason = match r.get(12) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let repository = match r.get(13) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let revision = match r.get(14) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let alert_version = match r.get(15) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let muted = match r.get(16) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let children = match r.get(17) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    drop(rows);
    drop(stmt);
    let archive = key.archive;
    let plan = match revision {
        None => None,
        Some(id) => {
            let event = match ledger::event(conn, archive, id) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            match event.change {
                Change::Schedule { plan, .. } => plan.map(|value| *value),
                _ => return Err(Domain::Reference.into()),
            }
        }
    };
    let reminder = match alert_version {
        None => Reminder::default(),
        Some(id) => {
            let event = match ledger::event(conn, archive, id) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            match event.change {
                Change::Remind { settings, .. } => settings,
                _ => return Err(Domain::Reference.into()),
            }
        }
    };
    let tags = match links(
        conn,
        key,
        "SELECT item_tag_name FROM item_tag WHERE item_tag_archive_id=?1 AND item_tag_item_id=?2 ORDER BY item_tag_name LIMIT 33",
    ) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let categories = match links(
        conn,
        key,
        "SELECT item_category_category_id FROM item_category WHERE item_category_archive_id=?1 AND item_category_item_id=?2 ORDER BY item_category_category_id LIMIT 33",
    ) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let item = Item {
        id: key.item,
        kind,
        title,
        purpose,
        note,
        status,
        parent,
        due,
        tags,
        categories,
        icon,
        accent,
    };
    Ok(Detail {
        explanation: Vec::new(),
        archive,
        version,
        item,
        created,
        updated,
        reason,
        repository,
        revision,
        plan,
        alert_version,
        reminder,
        muted,
        children,
    })
}

/// Decode a nullable civil date, reporting corruption instead of treating it as absent.
pub(crate) fn parse_due(date: Option<&str>) -> Result<Option<jiff::civil::Date>, Error> {
    match date {
        Some(text) => match text.parse() {
            Ok(value) => Ok(Some(value)),
            Err(error) => Err(Error::Domain(Domain::Time(error))),
        },
        None => Ok(None),
    }
}

/// Read a bounded link list in storage order.
fn links<T: rusqlite::types::FromSql>(
    conn: &Connection,
    key: Ref,
    sql: &str,
) -> Result<Vec<T>, Error> {
    let mut stmt = match conn.prepare_cached(sql) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let rows = match stmt.query_map(params![key.archive, key.item], |r| r.get(0)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut out = Vec::new();
    for row in rows {
        if out.len() >= 32 {
            return Err(Domain::Limit.into());
        }
        match row {
            Ok(value) => out.push(value),
            Err(error) => return Err(error.into()),
        }
    }
    Ok(out)
}
