//! Closed goal windows, explicit skips and corrections must agree across a clipped report.
use super::{
    Assignment, Cadence, Change, Error, Item, Mutation, Outcome, Plan, Rule, Timestamp, Uuid, setup,
};
use jiff::civil::{date, time};
use sillok_core::{
    chores::Mark,
    client::{Pane, Query, Ref},
    schedule::rule::Period,
};

#[test]
fn weekly_marks_use_the_actual_slot_and_only_one_deadline() -> Result<(), Error> {
    let dir = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let start = match "2026-03-02T06:00:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (mut vault, _, _) = match setup(&dir.path().join("weekly.db"), start) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let key = Ref {
        archive: vault.personal(),
        item: Uuid::now_v7(),
    };
    let monday = date(2026, 3, 2);
    let rule = Rule::new(
        monday.at(8, 0, 0, 0),
        "UTC".into(),
        Cadence::Goal {
            target: 2,
            period: Period::Week { week_start: 0 },
            reminders: vec![time(8, 0, 0, 0)],
        },
    );
    let item = Box::new(Item {
        id: key.item,
        title: "Stretch after breakfast".into(),
        ..Item::default()
    });
    let plan = Plan {
        assignment: Assignment::Anyone,
        rule,
        from: start,
        follow_device: None,
        measure: None,
    };
    match vault.commit(
        key.archive,
        vec![
            Mutation {
                id: Uuid::now_v7(),
                change: Change::Save { base: None, item },
            },
            Mutation {
                id: Uuid::now_v7(),
                change: Change::Schedule {
                    base: None,
                    item: key.item,
                    plan: Some(Box::new(plan)),
                },
            },
        ],
        start,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let now = match "2026-03-16T09:00:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let wednesday = date(2026, 3, 4);
    let mut query = Query::today(wednesday, "UTC".into());
    query.only = Some(key);
    let page = match vault.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(page.timeline.iter().all(|tick| tick.key == key));
    let Some(slot) = page.timeline.iter().find_map(|tick| tick.planned) else {
        return Err(sillok_core::Error::Reference.into());
    };
    let check = Uuid::now_v7();
    match vault.act(check, slot, Outcome::Done { amount: 1 }, None, now) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    query.pane = Pane::Insights;
    query.date = monday;
    let report = match vault.report(&query, 15, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let chore = &report.chores.rows[0];
    assert_eq!((chore.checked, chore.gaps), (1, 1));
    assert_eq!(chore.last_gap, Some(date(2026, 3, 15)));
    assert_eq!(chore.marks[0], Mark::Rest);
    assert_eq!(chore.marks[2], Mark::Partial);
    assert_eq!(chore.marks[14], Mark::Open);
    query.date = date(2026, 3, 5);
    let clipped = match vault.report(&query, 4, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(clipped.chores.rows[0].marks, [Mark::Rest; 4]);
    match vault.act(Uuid::now_v7(), slot, Outcome::Undo, Some(check), now) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    query.date = monday;
    let undo = match vault.report(&query, 14, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(undo.chores.rows[0].gaps, 2);
    assert_eq!(undo.chores.rows[0].marks[6], Mark::Gap);
    Ok(())
}
