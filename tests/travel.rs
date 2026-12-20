//! Confirmed timezone changes preserve earlier wall opportunities and cannot migrate on another device.
use jiff::{Timestamp, civil::date};
use sillok::vault::{migration, profile::Vault};
use sillok_core::{
    client::{Mutation, Query, Ref},
    policy::Assignment,
    schedule::rule::{Cadence, Pattern, Rule},
    task::{Change, Item, Plan, Reminder},
};
use sillok_wire::{box_key::Cost, local::Kit};
use uuid::Uuid;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn fixture(dir: &std::path::Path, here: bool) -> Result<(Vault, Ref)> {
    let path = dir.join("test.db");
    let pass = "an isolated synthetic password";
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match migration::enroll(&path, pass, &kit, false, Cost::PORTABLE) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let mut v = match Vault::unlock(&path, pass) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let key = Ref {
        archive: v.personal(),
        item: Uuid::now_v7(),
    };
    let item = key.item;
    let at = date(2026, 3, 4).at(8, 0, 0, 0);
    let rule = Rule::new(
        at,
        "UTC".into(),
        Cadence::Calendar {
            every: 1,
            pattern: Pattern::Daily,
            times: vec![at.time()],
        },
    );
    let from = match "2026-03-04T07:00:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let follow_device = Some(if here { v.device() } else { Uuid::now_v7() });
    let plan = Plan {
        from,
        rule,
        assignment: Assignment::Anyone,
        measure: None,
        follow_device,
    };
    let changes = vec![
        Mutation {
            id: Uuid::now_v7(),
            change: Change::Save {
                base: None,
                item: Box::new(Item {
                    id: item,
                    title: "Morning".into(),
                    ..Default::default()
                }),
            },
        },
        Mutation {
            id: Uuid::now_v7(),
            change: Change::Schedule {
                item,
                base: None,
                plan: Some(Box::new(plan)),
            },
        },
        Mutation {
            id: Uuid::now_v7(),
            change: Change::Remind {
                seen: Vec::new(),
                item,
                base: None,
                settings: Reminder {
                    enabled: true,
                    ..Default::default()
                },
            },
        },
    ];
    match v.commit(key.archive, changes, from) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok((v, key))
}

/// A flight west should not create a second 08:00 today after 08:00 UTC already passed.
#[test]
fn westbound_does_not_repeat_an_elapsed_slot() -> Result<()> {
    let dir = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (mut v, key) = match fixture(dir.path(), true) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let now = match "2026-03-04T12:00:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let query = Query::today(date(2026, 3, 4), "America/Los_Angeles".to_owned());
    let old = match v.generation() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let preview = match v.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Some(travel) = preview.travel else {
        return Err("missing proposal".into());
    };
    let after = match v.generation() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(old, after);
    let next = match "2026-03-05T16:00:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(travel.request.next_ms, next.as_millisecond());
    let repeated = travel.request.clone();
    match v.travel(travel.request, true, now) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    assert!(v.travel(repeated, true, now).is_err());
    let view = match v.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(view.travel.is_none());
    let tomorrow = Query::today(date(2026, 3, 5), query.zone);
    let calendar = match v.page(&tomorrow, now) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(
        calendar
            .timeline
            .iter()
            .any(|tick| tick.key == key && tick.when == next)
    );
    Ok(())
}

#[test]
fn keep_is_local_and_only_the_designated_device_offers_a_change() -> Result<()> {
    let now = match "2026-03-04T07:15:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let query = Query::today(date(2026, 3, 4), "Asia/Seoul".to_owned());
    for here in [false, true] {
        let dir = match tempfile::tempdir() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let (mut v, key) = match fixture(dir.path(), here) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let preview = match v.page(&query, now) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        assert_eq!(preview.travel.is_some(), here);
        if let Some(travel) = preview.travel {
            let old = travel.request.revision;
            match v.travel(travel.request, false, now) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            let view = match v.page(&query, now) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            assert!(view.travel.is_none());
            let detail = match v.detail(key) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            assert_eq!(detail.revision, Some(old));
        }
    }
    Ok(())
}

#[test]
fn westbound_cancels_future_original_before_registering_its_successor() -> Result<()> {
    let dir = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (mut v, _) = match fixture(dir.path(), true) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let now = match "2026-03-04T07:15:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let query = Query::today(date(2026, 3, 3), "America/Los_Angeles".to_owned());
    let pending = match v.horizon(now, 2) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Some(first) = pending.upcoming.first() else {
        return Err("missing alarm".into());
    };
    let preview = match v.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Some(travel) = preview.travel else {
        return Err("missing suggestion".into());
    };
    let next = travel.request.next_ms;
    match v.travel(travel.request, true, now) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let updated = match v.horizon(now, 2) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(updated.cancel.contains(&first.handle));
    assert_eq!(updated.upcoming.first().map(|v| v.fire), Some(next));
    assert!(next > first.fire);
    Ok(())
}
