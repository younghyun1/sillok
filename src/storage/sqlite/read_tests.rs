//! Check the day projection against the same Work log that a prior database uses.
use super::{
    open::{OpenMode, Store},
    writes::Stamp,
};
use crate::{
    domain::{
        event::{context::WorkContext, kind::EventKind as Kind},
        id::RecordId,
        record::RecordStatus as Status,
        time::Timestamp,
        tree::build_forest,
    },
    error::SillokError as Error,
};

/// Time attribution is by occurrence, independent of insertion order.
fn stamp(ms: i64) -> Stamp {
    Stamp {
        event_at: Timestamp::from_millis(ms),
        recorded_at: Timestamp::now(),
        backfilled: true,
        actor: "fixture".into(),
        context: WorkContext::default(),
    }
}

/// Change the status or just a note so the projection must distinguish two amendment labels.
fn amend(record_id: RecordId, status: Option<Status>) -> Kind {
    Kind::RecordAmended {
        record_id,
        status,
        text: None,
        purpose: None,
        clear_purpose: false,
        tags: None,
        note: Some("changed".into()),
        clear_note: false,
    }
}

/// A single touched leaf has over two parameter batches of context.
#[test]
fn unbounded_depth_in_one_snapshot_stops_at_hidden_ancestors() -> Result<(), Error> {
    let dir = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut db = match Store::open(&dir.path().join("fixture.db"), OpenMode::Create) {
        Ok(Some(store)) => store,
        Ok(None) => return Err(Error::Usage("missing fixture".into())),
        Err(error) => return Err(error),
    };
    let mut parent = None;
    let mut records = Vec::new();
    let mut ids = Vec::new();
    for _ in 0..1050 {
        let id = RecordId::new_v7();
        records.push(Kind::TaskRecorded {
            record_id: id,
            parent_id: parent.replace(id),
            text: "history".into(),
            purpose: None,
            tags: vec!["context".into()],
            status: Status::Active,
        });
        ids.push(id);
    }
    match db.append_all(stamp(0), records) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let leaf = ids[1049];
    match db.append(stamp(11), amend(leaf, None)) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match db.append(stamp(10), amend(leaf, Some(Status::Completed))) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match db.append(stamp(11), amend(leaf, Some(Status::Active))) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match db.append(stamp(12), amend(leaf, Some(Status::Completed))) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let (start, end) = (Timestamp::from_millis(10), Timestamp::from_millis(12));
    let (records, activity) = match db.day(start, end) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(records.len(), 1050);
    assert!(records.iter().all(|r| r.tags == ["context"]));
    assert_eq!(activity.len(), 1);
    let forest = match build_forest(&records, activity) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(forest[0].record.id, ids[0]);
    assert_eq!(forest[1049].activity, ["completed", "amended"]);
    assert_eq!(forest[1049].depth, 1049);
    let branch = match db.subtree(ids[0]) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(branch.len(), 1050);
    let (_, boundary) = match db.day(end, Timestamp::from_millis(13)) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(boundary[&leaf], ["completed"]);
    match db.append(
        stamp(20),
        Kind::RecordRetracted {
            record_id: ids[1000],
            reason: "hidden".into(),
        },
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let (short, activity) = match db.day(start, end) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let forest = match build_forest(&short, activity) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(forest.len(), 49);
    assert_eq!(forest[0].record.id, ids[1001]);
    let branch = match db.subtree(ids[0]) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(branch.len(), 1000);
    let missing = match db.subtree(RecordId::new_v7()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(missing.is_empty());
    Ok(())
}

#[test]
fn activity_is_unique_with_time_then_insertion_order() -> Result<(), Error> {
    let dir = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut db = match Store::open(&dir.path().join("fixture.db"), OpenMode::Create) {
        Ok(Some(store)) => store,
        Ok(None) => return Err(Error::Usage("missing fixture".into())),
        Err(error) => return Err(error),
    };
    let id = RecordId::new_v7();
    match db.append_all(
        stamp(0),
        vec![
            Kind::TaskRecorded {
                record_id: id,
                parent_id: None,
                text: "work".into(),
                purpose: None,
                tags: Vec::new(),
                status: Status::Completed,
            },
            amend(id, Some(Status::Active)),
            amend(id, Some(Status::Completed)),
            Kind::RecordMoved {
                record_id: id,
                parent_id: None,
            },
            Kind::RecordRetracted {
                record_id: id,
                reason: "temporary".into(),
            },
            Kind::RecordRestored { record_id: id },
            amend(id, None),
        ],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let tx = match db.conn.unchecked_transaction() {
        Ok(tx) => tx,
        Err(error) => return Err(error.into()),
    };
    let (rows, activity) = match db.day(Timestamp::from_millis(0), Timestamp::from_millis(1)) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(rows.len(), 1);
    assert_eq!(
        activity[&id],
        [
            "recorded",
            "amended",
            "completed",
            "moved",
            "retracted",
            "restored"
        ]
    );
    assert!(!db.conn.is_autocommit());
    match tx.commit() {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
