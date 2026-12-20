//! The canonical legacy projection, Work cards and exported event bytes must
//! agree across a reconnect, even when two devices had the same clock.
use super::{
    commit, detail,
    work_fixtures::{canon, cli, fixture, save, ui},
};
use crate::{
    domain::{event::kind::EventKind, id::RecordId},
    error::SillokError as Error,
};
use sillok_core::client::Ref;
use uuid::Uuid;
#[test]
fn late_partial_cli_amendment_and_gui_save_converge_across_deletion() -> Result<(), Error> {
    let (_dir, vault, s) = match fixture() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let item = Uuid::from_u128(100);
    let key = Ref {
        archive: s.work,
        item,
    };
    let record_id = RecordId::from_bytes(*item.as_bytes());
    let birth = match ui(s, 1, save(item, None, None, "First"), 1, false) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let left = match ui(s, 2, save(item, None, Some(1), "Left"), 5, false) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let right = match ui(s, 3, save(item, None, Some(1), "Right"), 5, false) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let late = match cli(
        s,
        4,
        EventKind::RecordAmended {
            record_id,
            text: Some("Older".into()),
            status: None,
            purpose: None,
            clear_purpose: false,
            tags: None,
            note: None,
            clear_note: false,
        },
        3,
    ) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let deletion = match cli(
        s,
        5,
        EventKind::RecordRetracted {
            record_id,
            reason: "Filed".into(),
        },
        4,
    ) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let restore = match cli(s, 6, EventKind::RecordRestored { record_id }, 8) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut previous = None;
    for batch in [
        [&birth, &left, &right, &late, &deletion, &restore],
        [&birth, &deletion, &late, &right, &left, &restore],
        [&birth, &restore, &right, &deletion, &late, &left],
        [&right, &left, &late, &deletion, &restore, &birth],
    ] {
        let tx = match vault.conn.unchecked_transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        for entry in batch {
            match commit::apply(&tx, entry, s) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        let duplicate = match commit::apply(&tx, &right, s) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert!(!duplicate);
        let card = match detail::load(&tx, key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(card.version, restore.id);
        assert_eq!((&*card.item.title, &*card.item.icon), ("Right", "Right"));
        assert!(card.reason.is_none());
        match canon(tx, &mut previous) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[test]
fn missing_parent_and_crossed_moves_repair_both_cards() -> Result<(), Error> {
    let (_dir, vault, s) = match fixture() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let a = Uuid::from_u128(101);
    let b = Uuid::from_u128(102);
    let c = Uuid::from_u128(103);
    let first = match ui(s, 1, save(a, None, None, "A"), 1, false) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let second = match ui(s, 2, save(b, None, None, "B"), 2, false) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let child = match ui(s, 3, save(c, Some(b), None, "C"), 3, false) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let move_a = match ui(s, 4, save(a, Some(b), Some(1), "A"), 5, true) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let move_b = match ui(s, 5, save(b, Some(a), Some(2), "B"), 6, true) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut previous = None;
    for batch in [
        [&first, &second, &child, &move_a, &move_b],
        [&child, &second, &first, &move_b, &move_a],
        [&first, &move_a, &child, &second, &move_b],
    ] {
        let tx = match vault.conn.unchecked_transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        for event in batch {
            match commit::apply(&tx, event, s) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        for (item, parent) in [(a, Some(b)), (b, None), (c, Some(b))] {
            let card = match detail::load(
                &tx,
                Ref {
                    archive: s.work,
                    item,
                },
            ) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            assert_eq!(card.item.parent, parent);
        }
        match canon(tx, &mut previous) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// A partial legacy amendment has no status. It must not turn a title edit into a second completion.
#[test]
fn legacy_completion_survives_renames_and_reopens_once() -> Result<(), Error> {
    use crate::domain::record::RecordStatus;
    use sillok_core::client::Query;
    let (_dir, vault, s) = match fixture() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let record_id = RecordId::from_bytes(*Uuid::from_u128(101).as_bytes());
    let first = match cli(
        s,
        1,
        EventKind::TaskRecorded {
            record_id,
            text: "Original".into(),
            parent_id: None,
            tags: Vec::new(),
            purpose: None,
            status: RecordStatus::Open,
        },
        1,
    ) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let amend = |n: u128, text: Option<String>, status| {
        cli(
            s,
            n,
            EventKind::RecordAmended {
                record_id,
                text,
                status,
                purpose: None,
                clear_purpose: false,
                tags: None,
                note: None,
                clear_note: false,
            },
            n as i64,
        )
    };
    let done = match amend(2, None, Some(RecordStatus::Completed)) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let rename = match amend(3, Some("Renamed".into()), None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let again = match amend(4, None, Some(RecordStatus::Completed)) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    for event in [first, done, rename, again] {
        match commit::apply(&vault.conn, &event, s) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let query = Query::today(jiff::civil::date(1970, 1, 1), "UTC".into());
    let page = match vault.page(&query, jiff::Timestamp::UNIX_EPOCH) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let finished: Vec<_> = page
        .timeline
        .iter()
        .filter(|t| t.finished.is_some())
        .collect();
    let [tick] = finished.as_slice() else {
        return Err(sillok_core::Error::Reference.into());
    };
    assert_eq!(tick.when.as_millisecond(), 2);
    assert_eq!(tick.label, "Completed · Renamed");
    let open = match amend(5, None, Some(RecordStatus::Open)) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match commit::apply(&vault.conn, &open, s) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let page = match vault.page(&query, jiff::Timestamp::UNIX_EPOCH) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(page.timeline.iter().all(|tick| tick.finished.is_none()));
    assert!(
        page.timeline
            .iter()
            .any(|t| t.label == "Reopened · Renamed")
    );
    Ok(())
}
