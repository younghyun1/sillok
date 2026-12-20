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
        limit: 3,
    };
    for page in 0..32 {
        let rows = match vault.page(&query, now) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if page == 0 {
            assert_eq!(rows.items.first().map(|r| r.key), Some(key));
            assert_eq!(rows.items.get(1).map(|r| r.key.item), Some(due));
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
