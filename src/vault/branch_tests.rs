//! Reorder independent offline branches while preserving their internal causality.
use super::{
    commit::{self, Session},
    detail, migration, preferences,
    profile::Vault,
};
use crate::error::SillokError as Error;
use jiff::Timestamp;
use rusqlite::{Connection, params};
use sillok_core::{
    client::Ref,
    policy::Assignment,
    schedule::rule::{Cadence, Rule},
    task::{Change, Event, Item, Plan, Reminder},
};
use sillok_wire::{box_key::Cost, local::Kit};
use uuid::Uuid;

/// Stable operation IDs make tie-breaking independent of test invocation time.
fn id(n: u8) -> Uuid {
    Uuid::from_u128(u128::from(n) + 100)
}

/// Commit an authenticated change through the same transaction as delivery.
fn apply(
    conn: &Connection,
    key: Ref,
    session: Session,
    n: u8,
    change: Change,
) -> Result<(), Error> {
    let mut event = Event {
        id: id(n),
        archive: key.archive,
        author: session.account,
        work: None,
        recorded: session.now,
        change,
    };
    if session.local {
        match preferences::prepare(conn, &mut event) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    match commit::apply(conn, &event, session) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(())
}

/// One self-contained reminder preference revision.
fn toggle(item: Uuid, parent: Option<u8>, enabled: bool) -> Change {
    Change::Remind {
        item,
        base: parent.map(id),
        seen: vec![],
        settings: Reminder {
            enabled,
            ..Reminder::default()
        },
    }
}

/// Construct a task body with a visible branch identity.
fn title(item: Uuid, parent: Option<u8>, text: &str) -> Change {
    Change::Save {
        item: Box::new(Item {
            id: item,
            title: text.into(),
            ..Item::default()
        }),
        base: parent.map(id),
    }
}

/// Competing edits at the same boundary cannot leave both revisions active.
fn schedule(item: Uuid, parent: Option<u8>, hour: i8) -> Change {
    let rule = Rule::new(
        jiff::civil::date(2030, 5, 1).at(hour, 0, 0, 0),
        "UTC".into(),
        Cadence::Once,
    );
    Change::Schedule {
        item,
        base: parent.map(id),
        plan: Some(Box::new(Plan {
            rule,
            assignment: Assignment::Anyone,
            measure: None,
            from: Timestamp::UNIX_EPOCH,
            follow_device: None,
        })),
    }
}

#[test]
fn disable_and_delete_win_even_when_unrelated_devices_continue_editing() -> Result<(), Error> {
    let temp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let path = temp.path().join("store");
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let password = "Synthetic local branch test";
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
    let key = Ref {
        archive: vault.personal,
        item: Uuid::now_v7(),
    };
    let item = key.item;
    for order in [[3, 4, 5, 6], [4, 3, 6, 5], [4, 6, 3, 5], [3, 4, 6, 5]] {
        let tx = match vault.conn.unchecked_transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match apply(&tx, key, session, 1, title(item, None, "Original")) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match apply(&tx, key, session, 2, toggle(item, None, true)) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        for n in order {
            let change = match n {
                3 | 5 => toggle(item, Some(2), false),
                4 => toggle(item, Some(2), true),
                _ => toggle(item, Some(4), true),
            };
            match apply(&tx, key, session, n, change) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        let muted = match detail::load(&tx, key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(muted.alert_version, Some(id(5)));
        assert!(!muted.reminder.enabled);
        let local = Session {
            local: true,
            ..session
        };
        match apply(&tx, key, local, 7, toggle(item, Some(5), true)) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match apply(&tx, key, local, 7, toggle(item, Some(5), true)) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let enabled = match detail::load(&tx, key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert!(enabled.reminder.enabled);
        let extras = match tx.query_row(
            "SELECT count(*) FROM observation WHERE observation_version_id=?",
            [id(7)],
            |r| r.get::<_, i64>(0),
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        assert_eq!(extras, 2);
        match tx.rollback() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    for reversed in [false, true] {
        let tx = match vault.conn.unchecked_transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match apply(&tx, key, session, 1, title(item, None, "Original")) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match apply(&tx, key, session, 8, schedule(item, None, 8)) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        for branch in [reversed, !reversed] {
            if branch {
                match apply(&tx, key, session, 9, schedule(item, Some(8), 9)) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                match apply(&tx, key, session, 12, schedule(item, Some(9), 12)) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
            } else {
                match apply(&tx, key, session, 10, schedule(item, Some(8), 10)) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
            }
        }
        let selected = match detail::load(&tx, key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(selected.revision, Some(id(10)));
        let active = match tx.query_row(
            "SELECT count(*) FROM schedule WHERE schedule_active=1",
            [],
            |r| r.get::<_, i64>(0),
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        assert_eq!(active, 1);
        for branch in [reversed, !reversed] {
            if branch {
                match apply(&tx, key, session, 13, title(item, Some(1), "Changed")) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                match apply(
                    &tx,
                    key,
                    session,
                    15,
                    title(item, Some(13), "Changed twice"),
                ) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
            } else {
                match apply(
                    &tx,
                    key,
                    session,
                    11,
                    Change::Trash {
                        item,
                        base: id(1),
                        reason: "Done".into(),
                    },
                ) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
            }
        }
        let deleted = match detail::load(&tx, key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(deleted.reason.as_deref(), Some("Done"));
        assert_eq!(deleted.item.title, "Original");
        let losers=match tx.query_row("SELECT count(*) FROM ledger WHERE ledger_archive_id=?1 AND ledger_item_id=?2 AND ledger_conflict=1",params![key.archive,item],|r|r.get::<_,i64>(0)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        assert_eq!(losers, 4);
        match tx.rollback() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}
