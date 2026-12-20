//! The public API used by desktop, CLI and the notification helper.

#[path = "routines/mobile.rs"]
mod mobile;
#[path = "routines/paging.rs"]
mod paging;
#[path = "routines/reports.rs"]
mod reports;

use jiff::{SignedDuration, Timestamp};
use sillok::{
    error::SillokError as Error,
    vault::{migration, profile::Vault},
};
use sillok_core::{
    action::Outcome,
    client::{Mutation, Occasion, Ref},
    policy::Assignment,
    schedule::{
        rule::{Cadence, Rule},
        slot::SlotKey,
    },
    task::{Change, Item, Plan, Reminder},
};
use sillok_wire::{box_key::Cost, local::Kit};
use uuid::Uuid;

const PASSWORD: &str = "a long synthetic routine password";

/// One encrypted profile that can be reopened after a simulated sleep.
fn setup(path: &std::path::Path, now: Timestamp) -> Result<(Vault, Ref, Occasion), Error> {
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match migration::enroll(path, PASSWORD, &kit, false, Cost::PORTABLE) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let mut vault = match Vault::unlock(path, PASSWORD) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let key = Ref {
        archive: vault.personal(),
        item: Uuid::now_v7(),
    };
    let item = Box::new(Item {
        id: key.item,
        title: "Water".into(),
        ..Item::default()
    });
    let rule = Rule::new(
        jiff::civil::date(2026, 3, 4).at(8, 0, 0, 0),
        "UTC".into(),
        Cadence::Interval {
            minutes: 60,
            within: None,
        },
    );
    let slot = match rule.first() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let plan = Box::new(Plan {
        rule,
        from: now,
        measure: None,
        assignment: Assignment::Anyone,
        follow_device: None,
    });
    let revision = Uuid::now_v7();
    let change = Change::Remind {
        base: None,
        item: key.item,
        settings: Reminder {
            enabled: true,
            ..Reminder::default()
        },
    };
    let items = vec![
        Mutation {
            id: Uuid::now_v7(),
            change: Change::Save { base: None, item },
        },
        Mutation {
            id: revision,
            change: Change::Schedule {
                base: None,
                item: key.item,
                plan: Some(plan),
            },
        },
        Mutation {
            id: Uuid::now_v7(),
            change,
        },
    ];
    match vault.commit(key.archive, items, now) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let id = SlotKey {
        archive: key.archive,
        series: key.item,
        revision,
        member: None,
        nominal: slot.nominal,
    };
    let occasion = Occasion {
        key: id,
        slot,
        outcome: None,
        actor: None,
        action: None,
        actual: None,
        eligible: true,
    };
    Ok((vault, key, occasion))
}

#[test]
fn task_versions_are_independent_of_rule_and_outcome_versions() -> Result<(), Error> {
    let tmp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let now = match "2026-03-04T07:58:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (mut vault, key, slot) = match setup(&tmp.path().join("store.db"), now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let before = match vault.detail(key) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut item = before.item;
    item.title = "Drink water".into();
    let edit = |base, item| Mutation {
        id: Uuid::now_v7(),
        change: Change::Save {
            base: Some(base),
            item: Box::new(item),
        },
    };
    match vault.commit(key.archive, vec![edit(before.version, item)], now) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let after = match vault.detail(key) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_ne!(after.version, before.version);
    assert_eq!(after.revision, Some(slot.key.revision));
    assert_eq!(after.alert_version, before.alert_version);
    assert!(
        vault
            .commit(key.archive, vec![edit(before.version, after.item)], now)
            .is_err()
    );
    let id = Uuid::now_v7();
    let done = Outcome::Done { amount: 1 };
    let first = match vault.act(id, slot, done, None, slot.slot.when) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let again = match vault.act(id, slot, done, None, slot.slot.when) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(first, again);
    assert!(
        vault
            .act(id, slot, Outcome::Skip, None, slot.slot.when)
            .is_err()
    );
    match vault.act(
        Uuid::now_v7(),
        slot,
        Outcome::Undo,
        Some(id),
        slot.slot.when,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let mut forged = slot;
    match forged_time(&mut forged) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    assert!(vault.act(Uuid::now_v7(), forged, done, None, now).is_err());
    let log = match vault.history(key, None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(log.len(), 6);
    Ok(())
}

/// Preserve ordinal and identity while forging an impossible resolved time.
fn forged_time(slot: &mut Occasion) -> Result<(), jiff::Error> {
    let time = match slot.slot.when.checked_add(SignedDuration::from_hours(1)) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    slot.slot.when = time;
    Ok(())
}
#[test]
fn only_the_latest_due_alert_is_claimed_and_a_click_cannot_repeat() -> Result<(), Error> {
    use sillok::vault::delivery::Click;
    let tmp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let now = match "2026-03-04T07:58:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let path = tmp.path().join("clock.db");
    let (mut vault, key, slot) = match setup(&path, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let next = match vault.wake_at() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(next, Some(slot.slot.when.as_millisecond()));
    let first = match vault.claim(now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(first.is_none());
    drop(vault);
    let mut vault = match Vault::unlock(&path, PASSWORD) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let noon = match "2026-03-04T12:00:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let value = match vault.claim(noon) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let alarm = match value {
        Some(v) => v,
        None => return Err(Error::operation("missing", "expected coalesced alert")),
    };
    assert_eq!(alarm.fire, noon.as_millisecond());
    match vault.submitted(alarm.handle, Some("first"), noon) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let repeat = match vault.claim(noon) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(repeat.is_none());
    match vault.click(alarm.handle, Click::Snooze, noon) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    assert!(vault.click(alarm.handle, Click::Skip, noon).is_err());
    let later = match noon.checked_add(SignedDuration::from_mins(10)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let value = match vault.claim(later) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let again = match value {
        Some(v) => v,
        None => return Err(Error::operation("missing", "expected snoozed alert")),
    };
    match vault.submitted(again.handle, Some("second"), later) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match vault.mute(key, true, later) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    assert!(vault.click(again.handle, Click::Done, later).is_err());
    let cancellations = match vault.cancellations() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(cancellations.iter().any(|c| c.handle == again.handle));
    let none = match vault.wake_at() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(none, None);
    Ok(())
}
