//! Cross-check the bounded implementation against the independent in-memory reducer.
use super::replay;
use crate::{
    domain::{
        event::{context::WorkContext, envelope::Event, kind::EventKind as Kind},
        id::RecordId,
        record::RecordStatus,
        reducer::replay as reference,
        time::Timestamp,
    },
    error::SillokError as Error,
    storage::sqlite::{doctor, events, rebuild, schema},
};
use rusqlite::Connection;
use std::collections::HashMap;

/// An explicit order key lets the test insert every event backwards.
fn entry(at: i64, kind: Kind) -> Result<Event, Error> {
    Event::create(
        Timestamp::from_millis(-at),
        Timestamp::from_millis(at),
        "fixture".into(),
        WorkContext::default(),
        kind,
    )
}

/// Deterministic UUID ordering includes a tail whose ID is less than all
/// members of a cycle. Cutting that tail must never be the chosen repair.
fn key(index: u16) -> RecordId {
    RecordId::from_bytes(u128::from(index).to_be_bytes())
}

/// Vary status and parent order across more than two projection pages.
fn birth(n: u16, parent: Option<RecordId>) -> Kind {
    Kind::TaskRecorded {
        record_id: key(n),
        parent_id: parent,
        text: format!("line {n}"),
        purpose: None,
        tags: vec!["tests".into(), "extra".into()],
        status: RecordStatus::Active,
    }
}

#[test]
fn repair_matches_the_reducer_then_detects_a_missing_row_and_a_changed_index() -> Result<(), Error>
{
    let mut db = match Connection::open_in_memory() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match schema::create(&db) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let tx = match db.transaction() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut timeline = Vec::new();
    for n in 1..=381 {
        let parent = match n {
            1 | 4 => Some(key(3)),
            2 => Some(key(4)),
            3 => Some(key(2)),
            5 => Some(key(5)),
            6 => Some(key(500)),
            7 => None,
            _ => Some(key(n - 1)),
        };
        let event = match entry(i64::from(n), birth(n, parent)) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        timeline.push(event);
    }
    for (at, kind) in [
        (900, birth(1, None)),
        (
            2,
            Kind::RecordRetracted {
                record_id: key(8),
                reason: "hold".into(),
            },
        ),
        (4, Kind::RecordRestored { record_id: key(8) }),
        (
            800,
            Kind::RecordMoved {
                record_id: key(7),
                parent_id: Some(key(380)),
            },
        ),
        (
            801,
            Kind::RecordMoved {
                record_id: key(230),
                parent_id: Some(key(6)),
            },
        ),
        (
            802,
            Kind::RecordMoved {
                record_id: key(7),
                parent_id: Some(key(380)),
            },
        ),
        (
            803,
            Kind::RecordMoved {
                record_id: key(230),
                parent_id: Some(key(7)),
            },
        ),
        (
            804,
            Kind::RecordMoved {
                record_id: key(381),
                parent_id: Some(key(500)),
            },
        ),
        (
            805,
            Kind::RecordRestored {
                record_id: key(500),
            },
        ),
        (806, Kind::Unknown),
    ] {
        let event = match entry(at, kind) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        timeline.push(event);
    }
    timeline.reverse();
    for event in &timeline {
        match events::insert(&tx, event) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let expected = reference::replay(&timeline);
    let mut actual = HashMap::new();
    let report = match replay::project(&tx, |record| {
        actual.insert(record.id, record);
        Ok(())
    }) {
        Ok(report) => report,
        Err(error) => return Err(error),
    };
    assert_eq!(report.unknown_events, expected.unknown_events);
    assert_eq!(report.events, timeline.len());
    assert_eq!(report.warnings.len(), expected.warnings.len());
    assert_eq!(actual, expected.records);
    match rebuild::rebuild(&tx) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let intact = match doctor::compare(&tx) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(intact.valid());
    match tx.execute("DELETE FROM record WHERE record_id=?", [key(381)]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match tx.execute(
        "UPDATE record SET record_text='different' WHERE record_id=?",
        [key(129)],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let broken = match doctor::compare(&tx) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(broken.mismatch_count, 2);
    match tx.execute(
        "UPDATE event SET event_occurred_at_ms=10 WHERE event_seq=1",
        [],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    assert!(doctor::compare(&tx).is_err());
    Ok(())
}

#[test]
fn warnings_are_bounded_for_orphaned_events() -> Result<(), Error> {
    let db = match Connection::open_in_memory() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match schema::create(&db) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    for n in 0..512 {
        let event = match entry(i64::from(n), Kind::RecordRestored { record_id: key(n) }) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match events::insert(&db, &event) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let report = match doctor::compare(&db) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(report.events, 512);
    assert_eq!(report.warnings.len(), 21);
    Ok(())
}
