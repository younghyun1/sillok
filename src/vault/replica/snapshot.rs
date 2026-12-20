//! Capture only fields visible in the current list. Historical event bodies and repository context stay local.

use crate::{
    error::SillokError as Error,
    vault::{evidence, ledger, profile::Vault},
};
use jiff::Timestamp;
use rusqlite::{Connection, Row};
use sillok_core::{
    Error as Domain,
    task::{Change, Event},
};
use sillok_wire::baseline::{Baseline, MAX_BYTES, MAX_RECORDS, Pivot};
use uuid::Uuid;

/// Prevent a large list from exhausting memory before it reaches the ciphertext limit.
struct Builder {
    state: Baseline,
    archive: Uuid,
    issuer: Uuid,
    now: Timestamp,
    bytes: usize,
}

impl Builder {
    fn push(&mut self, id: Uuid, change: Change) -> Result<(), Error> {
        let event = Event {
            id,
            archive: self.archive,
            author: self.issuer,
            recorded: self.now,
            change,
        };
        let encoded = match serde_json::to_vec(&event) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        self.bytes += encoded.len() + 1;
        if self.bytes > MAX_BYTES || self.state.values.len() >= MAX_RECORDS {
            return Err(Domain::Limit.into());
        }
        self.state.values.push(event);
        Ok(())
    }

    /// Preserve graph order without exposing a deleted parent's identity or former title.
    fn items(&mut self, conn: &Connection) -> Result<(), Error> {
        let mut stmt=match conn.prepare("WITH RECURSIVE visible AS (
            SELECT i.*,p.item_id AS parent FROM item i LEFT JOIN item p ON p.item_archive_id=i.item_archive_id
            AND p.item_id=i.item_parent_id AND p.item_reason IS NULL
            WHERE i.item_archive_id=?1 AND i.item_reason IS NULL),
            tree(id,level) AS (SELECT item_id,0 FROM visible WHERE parent IS NULL
            UNION ALL SELECT item_id,level+1 FROM tree JOIN visible ON parent=id WHERE level<64)
            SELECT item_id,item_version,item_kind,item_title,item_purpose,item_note,item_status,parent,item_due,item_icon,item_accent,
            (SELECT json_group_array(item_tag_name) FROM item_tag WHERE item_tag_archive_id=?1 AND item_tag_item_id=item_id),
            (SELECT json_group_array(hex(item_category_category_id)) FROM item_category
             WHERE item_category_archive_id=?1 AND item_category_item_id=item_id)
            FROM tree JOIN visible ON id=item_id ORDER BY level,item_id LIMIT 32769") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut rows = match stmt.query([self.archive]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut count = 0;
        loop {
            let row = match rows.next() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let Some(row) = row else {
                break;
            };
            let (version, item) = match super::item::read_item(row) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            match self.push(
                version,
                Change::Save {
                    base: None,
                    item: Box::new(item),
                },
            ) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            count += 1;
        }
        drop(rows);
        let total: i64 = match conn.query_row(
            "SELECT count(*) FROM item WHERE item_archive_id=?1 AND item_reason IS NULL",
            [self.archive],
            |r| r.get(0),
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if count != total {
            return Err(Domain::Reference.into());
        }
        Ok(())
    }

    /// Only current revisions and collective completion anchors are needed by a new participant.
    fn rules(&mut self, conn: &Connection) -> Result<(), Error> {
        let mut stmt=match conn.prepare("SELECT l.ledger_body,o.ledger_body,outcome_depth,baseline_anchor_body
            FROM schedule s JOIN item ON item_archive_id=?1 AND item_id=schedule_item_id AND item_reason IS NULL
            JOIN ledger l ON l.ledger_archive_id=?1 AND l.ledger_id=schedule_revision
            LEFT JOIN outcome ON outcome_archive_id=?1 AND outcome_id=(
               SELECT x.outcome_id FROM outcome x WHERE x.outcome_archive_id=?1 AND x.outcome_revision=s.schedule_revision
               AND x.outcome_member=zeroblob(16) AND x.outcome_winner=1 AND x.outcome_closed=1
               AND s.schedule_frequency='after' ORDER BY x.outcome_depth DESC,x.outcome_id DESC LIMIT 1)
            LEFT JOIN ledger o ON o.ledger_archive_id=?1 AND o.ledger_id=outcome_id
            LEFT JOIN baseline_anchor ON baseline_anchor_archive_id=?1 AND baseline_anchor_revision=s.schedule_revision
            WHERE s.schedule_archive_id=?1 AND s.schedule_current=1
            UNION ALL SELECT ledger_body,NULL,NULL,NULL FROM preference
            JOIN ledger ON ledger_archive_id=?1 AND ledger_id=preference_version
            JOIN item ON item_archive_id=?1 AND item_id=preference_item_id AND item_reason IS NULL WHERE preference_archive_id=?1") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut rows = match stmt.query([self.archive]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        loop {
            let row = match rows.next() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let Some(row) = row else {
                break;
            };
            let raw: Vec<u8> = match row.get(0) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let mut event = match ledger::decode(&raw) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            match &mut event.change {
                Change::Schedule { base, plan, .. } => {
                    *base = None;
                    if let Some(plan) = plan {
                        plan.from = plan.from.max(self.now);
                    }
                    match self.pivot(row, event.id) {
                        Ok(_) => {}
                        Err(error) => return Err(error),
                    }
                }
                Change::Remind { base, .. } => *base = None,
                _ => return Err(Domain::Reference.into()),
            }
            match self.push(event.id, event.change) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn pivot(&mut self, row: &Row<'_>, revision: Uuid) -> Result<(), Error> {
        let raw: Option<Vec<u8>> = match row.get(1) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let anchor = match raw {
            Some(bytes) => {
                let action = match evidence::action(&bytes) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                let depth = match row.get(2) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                action.anchor(depth)
            }
            None => {
                let raw: Option<Vec<u8>> = match row.get(3) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                let value = match raw.as_deref().map(serde_json::from_slice).transpose() {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                value
            }
        };
        if let Some(anchor) = anchor {
            self.state.pivots.push(Pivot { revision, anchor });
        }
        Ok(())
    }
}

impl Vault {
    /// Current includes completed visible items, views and categories. Check-in history is excluded.
    pub(super) fn snapshot(&self, archive: Uuid, now: Timestamp) -> Result<Baseline, Error> {
        let catalog = match self.catalog(Some(archive)) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut builder = Builder {
            state: Baseline::default(),
            archive,
            issuer: self.account,
            now,
            bytes: 0,
        };
        let mut added = std::collections::BTreeSet::new();
        let mut waiting = catalog.groups;
        while !waiting.is_empty() {
            let previous = waiting.len();
            let mut rest = Vec::new();
            for entry in waiting {
                if entry.2.parent.is_none_or(|id| added.contains(&id)) {
                    added.insert(entry.2.id);
                    match builder.push(
                        entry.1,
                        Change::Group {
                            base: None,
                            category: entry.2,
                        },
                    ) {
                        Ok(_) => {}
                        Err(error) => return Err(error),
                    }
                } else {
                    rest.push(entry);
                }
            }
            if rest.len() == previous {
                return Err(Domain::Reference.into());
            }
            waiting = rest;
        }
        for (_, version, view) in catalog.views {
            match builder.push(version, Change::Filter { base: None, view }) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        match builder.items(&self.conn) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match builder.rules(&self.conn) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(builder.state)
    }
}
