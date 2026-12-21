//! Paging through a large inbox must not hide scheduled work or forget the day's activity.
use super::{
    Assignment, Cadence, Change, Error, Item, Mutation, Plan, Ref, Rule, SignedDuration, Timestamp,
    Uuid, setup,
};
use sillok_core::{
    client::{Pane, Query},
    task::Status,
};
use std::collections::BTreeSet;

/// Include both newly edited tasks and a quiet season full of inactive schedules.
#[test]
fn today_paginates_across_sections_and_preserves_completed_activity() -> Result<(), Error> {
    let tmp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let start = match "2026-03-04T07:58:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (mut vault, key, _) = match setup(&tmp.path().join("store.db"), start) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let now = match start.checked_add(SignedDuration::from_secs(60)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let date = jiff::civil::date(2026, 3, 4);
    let mut changes = Vec::new();
    let mut expected = BTreeSet::from([key]);
    let mut due = Uuid::nil();
    let mut completed = Uuid::nil();
    for index in 0..80 {
        let item = Uuid::now_v7();
        let mut row = Item {
            id: item,
            title: format!("Inbox {index}"),
            ..Item::default()
        };
        if index == 22 {
            row.due = Some(date);
            due = item;
        }
        if index == 25 {
            row.status = Status::Completed;
            completed = item;
        }
        changes.push(Mutation {
            id: Uuid::now_v7(),
            change: Change::Save {
                base: None,
                item: Box::new(row),
            },
        });
        if index < 20 {
            let plan = Plan {
                from: now,
                rule: Rule::new(
                    jiff::civil::date(2027, 3, 4).at(8, 0, 0, 0),
                    "UTC".into(),
                    Cadence::Once,
                ),
                assignment: Assignment::Anyone,
                measure: None,
                follow_device: None,
            };
            changes.push(Mutation {
                id: Uuid::now_v7(),
                change: Change::Schedule {
                    base: None,
                    item,
                    plan: Some(Box::new(plan)),
                },
            });
        } else if index != 25 {
            expected.insert(Ref {
                archive: key.archive,
                item,
            });
        }
    }
    match vault.commit(key.archive, changes, now) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let mut query = Query {
        pane: Pane::Today,
        date,
        zone: "UTC".into(),
        archive: None,
        text: String::new(),
        area: Default::default(),
        category: None,
        view: None,
        parent: None,
        only: None,
        after: None,
        number: None,
        outline: None,
        limit: 3,
    };
    let count = expected.len() as u32;
    for page in 0..32 {
        let rows = match vault.page(&query, now) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut request = query.clone();
        request.after = None;
        request.number = Some(page + 1);
        let jump = match vault.page(&request, now) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(
            jump.pagination,
            Some(sillok_core::paging::Pagination::new(count, 3, page + 1))
        );
        assert!(
            jump.items
                .iter()
                .map(|c| c.key)
                .eq(rows.items.iter().map(|c| c.key))
        );
        if page == 0 {
            assert_eq!(rows.items.first().map(|r| r.key.item), Some(due));
            assert_eq!(rows.items.get(1).map(|r| r.key), Some(key));
            assert_eq!(
                rows.items
                    .iter()
                    .filter_map(|r| r.section.as_deref())
                    .collect::<Vec<_>>(),
                ["Now", "Later", "Any time"]
            );
            assert!(
                rows.timeline
                    .iter()
                    .any(|t| t.key.item == completed && t.planned.is_none())
            );
        }
        assert!(!rows.items.is_empty());
        for card in rows.items {
            assert!(expected.remove(&card.key));
        }
        let Some(after) = rows.next else { break };
        query.after = Some(after);
    }
    assert!(expected.is_empty());
    query.after = None;
    query.text = "Water".into();
    let filtered = match vault.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(filtered.timeline.iter().all(|t| t.key == key));
    query.archive = Some(vault.work());
    let work = match vault.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(work.items.is_empty() && work.timeline.is_empty());
    match vault.doctor() {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(())
}

/// A wake boundary reclassifies a snoozed row without altering its nominal slot or writing an event.
#[test]
fn agenda_tracks_wall_time_and_wakes_before_the_next_slot() -> Result<(), Error> {
    let tmp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let start = match "2026-03-04T07:58:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (mut vault, key, slot) = match setup(&tmp.path().join("agenda"), start) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let date = jiff::civil::date(2026, 3, 4);
    let yesterday = match date.yesterday() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let changes = [
        ("Any", None),
        ("Past", Some(yesterday)),
        ("Today", Some(date)),
    ]
    .into_iter()
    .map(|(name, due)| Mutation {
        id: Uuid::now_v7(),
        change: Change::Save {
            base: None,
            item: Box::new(Item {
                id: Uuid::now_v7(),
                title: name.into(),
                due,
                ..Item::default()
            }),
        },
    })
    .collect();
    match vault.commit(key.archive, changes, start) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let query = Query::today(date, "UTC".into());
    let page = match vault.page(&query, start) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let sections = |page: &sillok_core::client::Page| {
        page.items
            .iter()
            .filter_map(|r| r.section.as_deref())
            .collect::<Vec<_>>()
            .join("/")
    };
    assert_eq!(sections(&page), "Overdue/Now/Later/Any time");
    assert_eq!(page.refresh_ms, Some(slot.slot.when.as_millisecond()));
    let due = match vault.page(&query, slot.slot.when) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(sections(&due), "Overdue/Now/Any time");
    let now = slot.slot.when;
    let until = match now.checked_add(SignedDuration::from_mins(10)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match vault.act(
        Uuid::now_v7(),
        slot,
        super::Outcome::Snooze { until },
        None,
        now,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let sleeping = match vault.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(sections(&sleeping), "Overdue/Now/Later/Any time");
    assert_eq!(sleeping.refresh_ms, Some(until.as_millisecond()));
    let snoozed = sleeping
        .items
        .iter()
        .find(|row| row.key == key)
        .and_then(|row| row.next);
    assert_eq!(snoozed.map(|at| at.list_time()), Some(until));
    assert_eq!(snoozed.map(|at| at.key), Some(slot.key));
    assert!(
        sleeping
            .timeline
            .iter()
            .any(|tick| tick.when == now && tick.planned == snoozed)
    );
    let awake = match vault.page(&query, until) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(sections(&awake), "Overdue/Now/Any time");
    assert_eq!(awake.generation, sleeping.generation);

    // A parked calendar page must expire at that local date's start, even with no scheduled items.
    let mut query = query;
    let tomorrow = match date.tomorrow() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    query.date = tomorrow;
    query.text = "Any".into();
    let tomorrow = match vault.page(&query, until) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let midnight = match "2026-03-05T00:00:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(tomorrow.refresh_ms, Some(midnight.as_millisecond()));
    assert_eq!(sections(&tomorrow), "");
    let today = match vault.page(&query, midnight) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(sections(&today), "Any time");
    Ok(())
}
