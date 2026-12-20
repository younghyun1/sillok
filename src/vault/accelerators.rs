//! Additive local projections. Never reinterpret or renumber a previously recorded event.
use super::{ledger, schema};
use crate::error::SillokError as Error;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use sillok_core::{schedule::clock::millis, task::Change};
use uuid::Uuid;

/// The marker is written only after all tables, derived columns and triggers exist.
pub(super) fn install(conn: &Connection) -> Result<(), Error> {
    match conn.execute_batch(include_str!("../../migrations/vault/0004/accelerators.sql")) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match super::lineage::install(conn) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(())
}

/// Upgrades earlier encrypted development profiles. Released v1 stores use the full copy migration.
pub(super) fn open(conn: &mut Connection, profile: Uuid) -> Result<(), Error> {
    match super::search::register(conn) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match schema::verify(conn, profile) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let revision = match conn
        .query_row(
            "SELECT store_meta_value FROM store_meta WHERE store_meta_key='vault_revision'",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match revision.as_deref() {
        Some("7") => return Ok(()),
        Some("6") => {
            let tx = match conn.transaction_with_behavior(TransactionBehavior::Immediate) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            match super::search_index::install(&tx) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            match tx.commit() {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            return Ok(());
        }
        Some("5") => {
            let tx = match conn.transaction_with_behavior(TransactionBehavior::Immediate) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            match super::replica::isolation::install(&tx) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            match tx.commit() {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            return Ok(());
        }
        Some("4") => {
            let tx = match conn.transaction_with_behavior(TransactionBehavior::Immediate) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            match super::work_replay::install(&tx) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            match tx.commit() {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            return Ok(());
        }
        Some("3") => return super::briefing::upgrade(conn),
        Some("2") => return super::lineage::review(conn),
        Some("1") => return super::lineage::upgrade(conn),
        Some(_) => {
            return Err(Error::datashape(
                "vault_revision",
                "Unsupported encrypted vault revision.",
            ));
        }
        None => {}
    }
    let tx = match conn.transaction_with_behavior(TransactionBehavior::Immediate) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match schema::replica(&tx) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let live=match tx.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('connection') WHERE name='connection_active_quic')",[],|r|r.get::<_,bool>(0)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !live {
        match tx.execute_batch("ALTER TABLE connection ADD COLUMN connection_active_quic INTEGER NOT NULL DEFAULT 0 CHECK(connection_active_quic IN (0,1));") {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    match tx.execute_batch(include_str!("../../migrations/vault/0004/backfill.sql")) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match activities(&tx) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match install(&tx) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match verify(&tx) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match tx.commit() {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Derive actual timestamps via Jiff. A batch retains labels and integer keys only.
fn activities(conn: &Connection) -> Result<(), Error> {
    let mut query=match conn.prepare("SELECT ledger_sequence,ledger_body FROM ledger WHERE ledger_body IS NOT NULL AND ledger_sequence>?1
        ORDER BY ledger_sequence LIMIT 128") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut write=match conn.prepare("UPDATE ledger SET ledger_activity_ms=json_extract(j.value,'$[1]'),ledger_label=json_extract(j.value,'$[2]')
        FROM json_each(?1) AS j WHERE ledger_sequence=json_extract(j.value,'$[0]')") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut after = 0_i64;
    let mut batch = Vec::with_capacity(128);
    loop {
        let mut rows = match query.query([after]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        loop {
            let row = match rows.next() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let Some(row) = row else { break };
            let seq = match row.get::<_, i64>(0) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let blob = match row.get_ref(1) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let data = match blob.as_blob() {
                Ok(value) => value,
                Err(_) => return Err(sillok_core::Error::Reference.into()),
            };
            let event = match ledger::decode(data) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let when = match &event.change {
                Change::Act { action } => action.at,
                _ => event.recorded,
            };
            batch.push((seq, millis(when), ledger::label(&event.change)));
            after = seq;
        }
        drop(rows);
        if batch.is_empty() {
            return Ok(());
        }
        let data = match serde_json::to_string(&batch) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let updates = match write.execute([data]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if updates != batch.len() {
            return Err(sillok_core::Error::Conflict.into());
        }
        if batch.len() < 128 {
            return Ok(());
        }
        batch.clear();
    }
}

/// Expensive counts belong in the explicit integrity check, never in a routine foreground read.
pub(crate) fn verify(conn: &Connection) -> Result<(), Error> {
    let broken=match conn.query_row("SELECT EXISTS(SELECT 1 FROM destination WHERE destination_pending<>(SELECT count(*) FROM outbox
          WHERE outbox_archive_id=destination_archive_id AND outbox_kind=destination_kind))
        OR EXISTS(SELECT 1 FROM item LEFT JOIN schedule ON schedule_archive_id=item_archive_id AND schedule_item_id=item_id AND schedule_current=1
          WHERE item_scheduled<>coalesce(schedule_enabled,0))",[],|r|r.get::<_,bool>(0)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if broken {
        return Err(Error::datashape(
            "projection",
            "Agenda or pending counts differ from the vault.",
        ));
    }
    Ok(())
}
