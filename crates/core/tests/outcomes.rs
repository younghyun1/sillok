//! Convergence under retries and reversal, without a database or system clock.

use jiff::civil::date;
use sillok_core::{
    Result,
    action::{Action, Outcome, Switch, replay},
    analytics::Summary,
    policy::{History, Scope},
    schedule::{
        rule::{Cadence, Rule},
        slot::SlotKey,
    },
};
use uuid::Uuid;

#[test]
fn concurrent_checkins_and_undo() -> Result<()> {
    let rule = Rule::new(date(2026, 3, 9).at(9, 0, 0, 0), "UTC".into(), Cadence::Once);
    let slot = match rule.first() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let id = Uuid::from_u128;
    let key = SlotKey {
        archive: id(1),
        series: id(2),
        revision: id(3),
        nominal: slot.nominal,
        member: None,
    };
    let a = Action {
        id: id(4),
        actor: id(10),
        key,
        slot,
        at: slot.when,
        outcome: Outcome::Done { amount: 1 },
        supersedes: None,
    };
    let b = Action {
        id: id(5),
        actor: id(11),
        ..a
    };
    let skip = Action {
        id: id(6),
        outcome: Outcome::Skip,
        ..a
    };
    let undo = Action {
        id: id(7),
        outcome: Outcome::Undo,
        supersedes: Some(b.id),
        ..b
    };
    for input in [
        [a, b, a, skip, undo],
        [skip, a, undo, b, b],
        [undo, skip, b, b, a],
    ] {
        let result = match replay(&input, a.actor) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(result.winner, Some(a));
        assert_eq!((result.checks, result.total), (1, 1));
    }
    assert!(replay(&[a, Action { id: a.id, ..skip }], a.actor).is_err());
    let mut counts = Summary::default();
    for winner in [Some(a), Some(a), Some(b), Some(skip), None, None] {
        counts.record(slot, winner, slot.when);
    }
    assert_eq!(
        (counts.done, counts.skipped, counts.percent()),
        (3, 1, Some(60))
    );
    assert_eq!(Summary::default().percent(), None);
    Ok(())
}

#[test]
fn sharing_and_concurrent_reminder_policy() -> Result<()> {
    let id = Uuid::from_u128;
    let previous = Scope {
        archive: id(1),
        stream: id(2),
        epoch: 3,
    };
    let next = Scope {
        epoch: 4,
        ..previous
    };
    assert!(History::Current.check(previous, next, 1).is_err());
    assert!(History::Full.check(previous, next, 1).is_ok());
    assert!(History::New.check(previous, next, 0).is_err());
    assert!(
        History::New
            .check(
                previous,
                Scope {
                    stream: id(3),
                    epoch: 1,
                    ..next
                },
                0
            )
            .is_ok()
    );
    let off = Switch {
        id: id(2),
        observed: Some(id(1)),
        enabled: false,
    };
    let on = Switch {
        id: id(3),
        enabled: true,
        ..off
    };
    let winner = match on.successor(off) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(winner, off);
    let later = match off.successor(Switch {
        observed: Some(off.id),
        ..on
    }) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(later.enabled);
    Ok(())
}
