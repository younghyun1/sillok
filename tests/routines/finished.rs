//! Completed activity uses actual event time, live corrections and each schedule's own quantity.
use super::{
    Assignment, Cadence, Change, Error, Item, Mutation, Outcome, Plan, Rule, SignedDuration,
    Timestamp, Uuid, Vault, setup,
};
use jiff::civil::date;
use sillok_core::{
    client::{Page, Patch, Query, Target},
    task::{Label, Measure, Status},
};

fn finished(page: &Page) -> usize {
    page.timeline
        .iter()
        .filter(|tick| tick.finished.is_some())
        .count()
}

/// Save a new title after closing a task. A second edit must not look like another completion.
fn edits(vault: &mut Vault, archive: Uuid, start: Timestamp) -> Result<(), Error> {
    let item = Uuid::now_v7();
    let first = Uuid::now_v7();
    let close = Uuid::now_v7();
    let edit = Uuid::now_v7();
    let mut query = Query::today(date(2026, 3, 4), "UTC".into());
    query.archive = Some(archive);
    let change = |id, base, title: &str, status| Mutation {
        id,
        change: Change::Save {
            base,
            item: Box::new(Item {
                id: item,
                title: title.into(),
                status,
                ..Item::default()
            }),
        },
    };
    match vault.commit(
        archive,
        vec![change(first, None, "First", Status::Open)],
        start,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let end = match start.checked_add(SignedDuration::from_mins(1)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match vault.patch(
        archive,
        &[Target {
            item,
            base: first,
            id: close,
        }],
        Patch::Status(Status::Completed),
        end,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let renamed = match end.checked_add(SignedDuration::from_mins(2)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match vault.commit(
        archive,
        vec![change(edit, Some(close), "Renamed", Status::Completed)],
        renamed,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let page = match vault.page(&query, renamed) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(finished(&page), 1);
    let Some(tick) = page.timeline.iter().find(|tick| tick.finished.is_some()) else {
        return Err(sillok_core::Error::Reference.into());
    };
    assert_eq!(tick.label, "Completed · Renamed");
    assert_eq!(tick.when, end);
    assert_eq!(tick.finished, Some(edit));
    assert!(
        page.timeline
            .iter()
            .any(|t| t.label == "Edited · Renamed" && t.finished.is_none())
    );
    let reopened = match renamed.checked_add(SignedDuration::from_mins(1)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match vault.patch(
        archive,
        &[Target {
            item,
            base: edit,
            id: Uuid::now_v7(),
        }],
        Patch::Status(Status::Open),
        reopened,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let page = match vault.page(&query, reopened) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(finished(&page), 0);
    assert!(
        page.timeline
            .iter()
            .any(|t| t.label == "Completed · Renamed")
    );
    assert!(
        page.timeline
            .iter()
            .any(|t| t.label == "Reopened · Renamed")
    );
    Ok(())
}

#[test]
fn completion_and_correction_keep_the_ledger_but_update_the_summary() -> Result<(), Error> {
    let tmp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let now = match "2026-03-04T07:58:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (mut vault, key, slot) = match setup(&tmp.path().join("daily"), now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let work = vault.work();
    match edits(&mut vault, key.archive, now) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match edits(&mut vault, work, now) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let mut query = Query::today(date(2026, 3, 4), "UTC".into());
    let check = Uuid::now_v7();
    match vault.act(check, slot, Outcome::Done { amount: 1 }, None, now) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let page = match vault.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(finished(&page), 1);
    let mut planned = page.timeline.iter().filter(|t| t.can_undo);
    let Some(check_in) = planned.next().and_then(|t| t.planned) else {
        return Err(sillok_core::Error::Reference.into());
    };
    assert!(planned.next().is_none());
    assert_eq!(check_in.action, Some(check));
    let Some(author) = check_in.actor else {
        return Err(sillok_core::Error::Reference.into());
    };
    assert!(check_in.can_undo(author, false));
    let peer = Uuid::now_v7();
    assert!(!check_in.can_undo(peer, false));
    assert!(check_in.can_undo(peer, true));
    let mut unavailable = check_in;
    unavailable.eligible = false;
    assert!(!unavailable.can_undo(author, true));
    unavailable.eligible = true;
    unavailable.outcome = Some(Outcome::Undo);
    assert!(!unavailable.can_undo(author, true));
    assert!(
        page.timeline
            .iter()
            .any(|t| t.finished.is_some() && t.when == now && t.key == key && t.planned.is_none())
    );
    query.archive = Some(work);
    let page = match vault.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(finished(&page), 0);
    let later = match now.checked_add(SignedDuration::from_secs(5)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match vault.act(Uuid::now_v7(), slot, Outcome::Undo, Some(check), later) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    query.archive = None;
    let page = match vault.page(&query, later) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(finished(&page), 0);
    assert!(!page.timeline.iter().any(|tick| tick.can_undo));
    assert!(
        page.timeline
            .iter()
            .any(|t| t.label.starts_with("Earlier check-in"))
    );
    Ok(())
}

/// Two plans can meet on one day. The row shows the latest due time while both slots remain on the rail.
#[test]
fn timeline_amount_comes_from_the_selected_revision() -> Result<(), Error> {
    let tmp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let start = match "2026-03-04T07:58:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (mut vault, key, slot) = match setup(&tmp.path().join("measure"), start) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let label = match Label::try_new("ml") {
        Ok(value) => value,
        Err(_) => return Err(sillok_core::Error::Reference.into()),
    };
    let first = slot.slot.when;
    let later = match first.checked_add(SignedDuration::from_mins(30)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let plan = Plan {
        assignment: Assignment::Anyone,
        from: later,
        measure: Some(Measure {
            unit: label,
            scale: 0,
            amount: 250,
        }),
        follow_device: None,
        rule: Rule::new(date(2026, 3, 4).at(9, 0, 0, 0), "UTC".into(), Cadence::Once),
    };
    match vault.commit(
        key.archive,
        vec![Mutation {
            id: Uuid::now_v7(),
            change: Change::Schedule {
                base: Some(slot.key.revision),
                item: key.item,
                plan: Some(Box::new(plan)),
            },
        }],
        later,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let time = match first.checked_add(SignedDuration::from_hours(1)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let query = Query::today(date(2026, 3, 4), "UTC".into());
    let page = match vault.page(&query, time) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let values: Vec<_> = page
        .timeline
        .iter()
        .filter_map(|tick| tick.planned.map(|slot| slot.amount))
        .collect();
    assert_eq!(values, [1, 250]);
    assert_eq!(page.items.first().map(|card| card.amount), Some(250));
    Ok(())
}
