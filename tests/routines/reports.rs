//! Activity is counted independently of the number of schedule pages or the duration of a civil day.

use super::{
    Assignment, Cadence, Change, Error, Item, Mutation, Plan, Rule, Timestamp, Uuid, setup,
};
use sillok_core::client::{Pane, Query, Ref};

#[test]
fn activity_and_planned_time_have_independent_sources() -> Result<(), Error> {
    let tmp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let first = match "2026-03-04T07:58:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let setup = match setup(&tmp.path().join("stats.db"), first) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let (mut v, water, _) = setup;
    let personal = v.personal();
    let work = v.work();
    let mut needle = Uuid::nil();
    for (i, at) in [
        "2026-03-08T06:59:59Z",
        "2026-03-08T07:00:00Z",
        "2026-03-09T05:59:59Z",
        "2026-03-09T06:00:00Z",
    ]
    .into_iter()
    .enumerate()
    {
        let time = match at.parse::<Timestamp>() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let id = Uuid::now_v7();
        if i == 1 {
            needle = id;
        }
        let item = Box::new(Item {
            id,
            title: format!("Boundary {i}"),
            ..Item::default()
        });
        match v.commit(
            work,
            vec![Mutation {
                id: Uuid::now_v7(),
                change: Change::Save { base: None, item },
            }],
            time,
        ) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let id = Uuid::now_v7();
    let item = Box::new(Item {
        id,
        title: "Extra schedule".into(),
        ..Item::default()
    });
    let date = jiff::civil::date(2026, 3, 7);
    let plan = Plan {
        assignment: Assignment::Anyone,
        from: first,
        follow_device: None,
        measure: None,
        rule: Rule::new(date.at(9, 0, 0, 0), "America/Denver".into(), Cadence::Once),
    };
    match v.commit(
        personal,
        vec![
            Mutation {
                id: Uuid::now_v7(),
                change: Change::Save { base: None, item },
            },
            Mutation {
                id: Uuid::now_v7(),
                change: Change::Schedule {
                    base: None,
                    item: id,
                    plan: Some(Box::new(plan)),
                },
            },
        ],
        first,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let mut query = Query::today(date, "America/Denver".into());
    query.pane = Pane::Insights;
    query.limit = 1;
    let one = match v.report(&query, 3, first) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(
        one.days.iter().map(|d| d.work).collect::<Vec<_>>(),
        vec![1, 2, 1]
    );
    assert!(one.next.is_some());
    query.after = one.next;
    let two = match v.report(&query, 3, first) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(two.days.iter().all(|d| d.work == 0));
    assert!(two.next.is_none());
    let total = one
        .days
        .iter()
        .chain(two.days.iter())
        .map(|d| d.counts.upcoming)
        .sum::<u64>();
    assert_eq!(total, 72);
    query.after = None;
    query.text = "Boundary 1".into();
    let filtered = match v.report(&query, 3, first) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(filtered.days.iter().map(|d| d.work).sum::<u64>(), 1);
    assert!(filtered.next.is_none());
    query.text.clear();
    query.only = Some(Ref {
        archive: work,
        item: needle,
    });
    let work_only = match v.report(&query, 3, first) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(work_only.days.iter().map(|d| d.work).sum::<u64>(), 1);
    query.only = Some(water);
    let water_only = match v.report(&query, 3, first) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(water_only.days.iter().all(|d| d.work == 0));
    assert_eq!(
        water_only
            .days
            .iter()
            .map(|d| d.counts.upcoming)
            .sum::<u64>(),
        71
    );
    assert!(water_only.next.is_none());
    assert!(water_only.refresh_ms.is_some());
    query.only = None;
    query.date = jiff::civil::date(2026, 3, 8);
    let next = match v.report(&query, 3, first) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(
        next.days.iter().map(|d| d.work).collect::<Vec<_>>(),
        [2, 1, 0]
    );
    query.zone = "UTC".into();
    let changed = match v.report(&query, 3, first) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(
        changed.days.iter().map(|d| d.work).collect::<Vec<_>>(),
        [2, 2, 0]
    );
    let item = Box::new(Item {
        id: Uuid::now_v7(),
        title: "Backfill".into(),
        ..Item::default()
    });
    let earlier = match "2026-03-08T01:00:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match v.commit(
        work,
        vec![Mutation {
            id: Uuid::now_v7(),
            change: Change::Save { base: None, item },
        }],
        earlier,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let filled = match v.report(&query, 3, first) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(
        filled.days.iter().map(|d| d.work).collect::<Vec<_>>(),
        [3, 2, 0]
    );
    Ok(())
}

/// Local midnight splits the two hourly slots. The first is done before its due time.
#[test]
fn early_check_in_updates_the_row_without_changing_adherence() -> Result<(), Error> {
    let tmp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let now = match "2026-03-04T07:58:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (mut vault, key, slot) = match setup(&tmp.path().join("early.db"), now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match vault.act(
        Uuid::now_v7(),
        slot,
        super::Outcome::Done { amount: 1 },
        None,
        now,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let mut query = Query::today(jiff::civil::date(2026, 3, 3), "America/Anchorage".into());
    query.only = Some(key);
    for (at, early, rate) in [(now, 1, None), (slot.slot.when, 0, Some(100))] {
        query.pane = Pane::History;
        let page = match vault.page(&query, at) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(page.items.len(), 1);
        let row = &page.items[0];
        assert!(row.next.is_none());
        assert_eq!(row.early, early);
        assert_eq!(row.recorded(), 1);
        assert_eq!(row.summary.percent(), rate);
        query.pane = Pane::Insights;
        let report = match vault.report(&query, 1, at) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(report.days[0].counts.percent(), rate);
        assert_eq!(report.days[0].counts, row.summary);
        // The frozen 08:00 UTC action belongs to Tuesday at 23:00 in Anchorage.
        let mut total = sillok_core::analytics::Summary::default();
        for hour in &report.hours {
            total += *hour;
        }
        assert_eq!(total, row.summary);
        assert_eq!(report.hours[24 + 23], row.summary);
    }
    Ok(())
}
