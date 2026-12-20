//! Independent CLI and GUI edits on a single private Work archive.
use super::{commit::Session, migration, profile::Vault};
use crate::{
    domain::{
        event::{
            context::WorkContext,
            envelope::{Event as Legacy, EventBody},
            kind::EventKind,
        },
        id::EventId,
        time::Timestamp as Instant,
    },
    error::SillokError as Error,
    storage::sqlite::doctor,
};
use jiff::Timestamp;

use sillok_core::task::{Change, Event, Item, WorkStamp};
use sillok_wire::{box_key::Cost, local::Kit};
use uuid::Uuid;

/// All fixtures belong to one disposable account, using a transaction per permutation.
pub(super) fn fixture() -> Result<(tempfile::TempDir, Vault, Session), Error> {
    let dir = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let path = dir.path().join("work");
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let password = "Synthetic cross-device edits";
    match migration::enroll(&path, password, &kit, false, Cost::PORTABLE) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let vault = match Vault::unlock(&path, password) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let session = Session {
        account: vault.account,
        work: vault.work,
        now: Timestamp::UNIX_EPOCH,
        local: false,
        epoch: None,
    };
    Ok((dir, vault, session))
}

/// Give each test edit a predictable identity independent of insertion order.
pub(super) fn ui(
    s: Session,
    n: u128,
    change: Change,
    ms: i64,
    moved: bool,
) -> Result<Event, Error> {
    let recorded = match Timestamp::from_millisecond(ms) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(Event {
        id: Uuid::from_u128(n),
        archive: s.work,
        author: s.account,
        recorded,
        work: Some(WorkStamp { at: s.now, moved }),
        change,
    })
}

/// CLI timestamps are independent of the later local receipt.
pub(super) fn cli(s: Session, n: u128, kind: EventKind, ms: i64) -> Result<Event, Error> {
    let id = Uuid::from_u128(n);
    let time = Instant::from_millis(ms);
    let legacy = match Legacy::from_body(EventBody {
        event_id: EventId::from_bytes(*id.as_bytes()),
        event_at: time,
        recorded_at: time,
        actor: "cli".into(),
        context: WorkContext::default(),
        kind,
    }) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let recorded = match Timestamp::from_millisecond(ms) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(Event {
        id,
        archive: s.work,
        author: s.account,
        recorded,
        work: None,
        change: Change::Legacy {
            canonical: legacy.raw,
        },
    })
}

/// Compare original event lines without relying on the SQLite sequence.
pub(super) fn canon(
    tx: rusqlite::Transaction<'_>,
    previous: &mut Option<String>,
) -> Result<(), Error> {
    let conn = &tx;
    let result = match doctor::compare(conn) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(result.valid(), "{:?}", result.mismatches);
    let lines=match conn.query_row("SELECT group_concat(event_json,char(10) ORDER BY event_recorded_at_ms,event_id) FROM event",[],|r|r.get(0)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if let Some(expected) = previous.replace(lines) {
        assert_eq!(Some(&expected), previous.as_ref());
    }
    match tx.rollback() {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Construct a complete GUI save. Due dates exist only in the new model.
pub(super) fn save(item: Uuid, parent: Option<Uuid>, base: Option<u128>, title: &str) -> Change {
    Change::Save {
        item: Box::new(Item {
            id: item,
            title: title.into(),
            parent,
            icon: title.into(),
            note: Some("Detail".into()),
            due: Some(jiff::civil::date(2030, 5, 9)),
            ..Item::default()
        }),
        base: base.map(Uuid::from_u128),
    }
}
