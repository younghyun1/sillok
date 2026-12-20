//! Transactional 1.x merge. The candidate set is staged inside the encrypted database.

use super::{ledger, plans, previous::Source, profile::Vault, work};
use crate::{
    domain::event::envelope::Event,
    error::SillokError as Error,
    storage::sqlite::{events, rebuild},
};
use jiff::Timestamp;
use rusqlite::{Connection, params};
use serde::Serialize;
use sillok_core::client::Ref;
use uuid::Uuid;

#[derive(Default, Serialize)]
pub struct Report {
    pub added: u64,
    pub identical: u64,
    pub conflicts: u64,
    pub replaced: u64,
    pub committed: bool,
}

impl Vault {
    /// Dry runs exercise the same merge and replay, then roll back. Only pinned legacy bytes may use the old tie-breaker.
    pub fn previous(&mut self, source: Source<'_>, apply: bool) -> Result<Report, Error> {
        match super::archive::access(&self.conn, self.work, self.account) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let tx = match self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match tx.execute_batch("CREATE TABLE import_pick(
            import_pick_id BLOB NOT NULL PRIMARY KEY, import_pick_body TEXT NOT NULL,
            import_pick_recorded INTEGER NOT NULL,import_pick_changed INTEGER NOT NULL DEFAULT 0) STRICT, WITHOUT ROWID; CREATE INDEX import_pick_recorded_idx ON import_pick(import_pick_recorded,import_pick_id);") {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        {
            let mut stmt=match tx.prepare("INSERT INTO import_pick VALUES(?1,?2,?3,0) ON CONFLICT(import_pick_id) DO UPDATE SET
                import_pick_body=?2,import_pick_recorded=?3 WHERE import_pick_body>?2") {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let outcome = source.read(self.work, |raw| {
                let event = match Event::parse(raw) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                match stmt.execute(params![
                    event.id().as_bytes(),
                    event.raw,
                    event.body.recorded_at.as_millis()
                ]) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                Ok(())
            });
            match outcome {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        let report = match merge(&tx, self.work, self.account, apply) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match tx.execute_batch("DROP TABLE import_pick") {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        if apply {
            match tx.commit() {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        } else {
            match tx.rollback() {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(report)
    }
}

fn merge(conn: &Connection, archive: Uuid, account: Uuid, apply: bool) -> Result<Report, Error> {
    let mut report = Report {
        committed: apply,
        ..Report::default()
    };
    let mut stmt=match conn.prepare("SELECT import_pick_body,event_json,ledger_legacy_id IS NOT NULL,
        EXISTS(SELECT 1 FROM sealed WHERE sealed_archive_id=?1 AND sealed_operation=import_pick_id)
        FROM import_pick INDEXED BY import_pick_recorded_idx LEFT JOIN event ON event_id=import_pick_id
        LEFT JOIN ledger ON ledger_archive_id=?1 AND ledger_id=import_pick_id ORDER BY import_pick_recorded,import_pick_id") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let rows = match stmt.query_map([archive], |r| {
        <(String, Option<String>, bool, bool)>::try_from(r)
    }) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    for row in rows {
        let (raw, existing, legacy, sealed) = match row {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let replace = match existing {
            Some(old) if old == raw => {
                report.identical += 1;
                continue;
            }
            Some(old) => {
                report.conflicts += 1;
                if sealed || !legacy {
                    return Err(sillok_core::Error::Collision.into());
                }
                if old < raw {
                    continue;
                }
                true
            }
            None => false,
        };
        let event = match Event::parse(raw) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let id = Uuid::from_bytes(event.id().as_bytes());
        let item = event
            .body
            .kind
            .record_id()
            .map(|id| Uuid::from_bytes(id.as_bytes()));
        match conn.execute(
            "UPDATE import_pick SET import_pick_changed=1 WHERE import_pick_id=?1",
            [id],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        if replace {
            match events::replace(conn, &event) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            match conn.execute("UPDATE ledger SET ledger_item_id=?3,ledger_recorded_ms=?4,ledger_activity_ms=?5,ledger_label=?6 WHERE ledger_archive_id=?1 AND ledger_id=?2",
                params![archive,id,item,event.body.recorded_at.as_millis(),event.body.event_at.as_millis(),event.body.kind.label()]) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            report.replaced += 1;
        } else {
            let inserted = match events::insert(conn, &event) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if !inserted {
                return Err(sillok_core::Error::Collision.into());
            }
            match conn.execute("INSERT INTO ledger(ledger_archive_id,ledger_id,ledger_item_id,ledger_author_id,
                ledger_recorded_ms,ledger_legacy_id,ledger_priority,ledger_local,ledger_activity_ms,ledger_label) VALUES(?1,?2,?3,?4,?5,?2,0,1,?6,?7)",
                params![archive,id,item,account,event.body.recorded_at.as_millis(),event.body.event_at.as_millis(),event.body.kind.label()]) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            report.added += 1;
        }
    }
    drop(stmt);
    if report.added + report.replaced != 0 {
        match rebuild::rebuild(conn) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match index(conn, archive, account) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match super::replica::keys::queue(conn, archive, "service") {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match super::replica::keys::queue(conn, archive, "git") {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match ledger::finish(conn, archive, Uuid::nil(), None, Timestamp::now(), false) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(report)
}

/// Refresh only the touched Work rows. New decorations, private schedules and categories are preserved.
fn index(conn: &Connection, archive: Uuid, account: Uuid) -> Result<(), Error> {
    let mut stmt=match conn.prepare("SELECT record_id,(SELECT event_id FROM event WHERE event_record_id=record_id
        ORDER BY event_recorded_at_ms DESC,event_id DESC LIMIT 1)
        FROM record WHERE record_id IN(SELECT event_record_id FROM event JOIN import_pick ON import_pick_id=event_id WHERE import_pick_changed=1)") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match stmt.query([]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let now = Timestamp::now();
    loop {
        let next = match rows.next() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let Some(row) = next else {
            break;
        };
        let (item, version) = match <(Uuid, Uuid)>::try_from(row) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let key = Ref { archive, item };
        match work::index(conn, key, version) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match plans::refresh(conn, key, account, now, true) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}
