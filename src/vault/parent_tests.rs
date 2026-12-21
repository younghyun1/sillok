//! The picker searches the active archive, independently of list, day and search pagination.
use super::{parents::Lookup, work_fixtures::fixture};
use crate::error::SillokError as Error;
use jiff::Timestamp;
use sillok_core::{
    client::Mutation,
    task::{Change, Item, Kind, Status},
};
use uuid::Uuid;

/// Keep equal timestamps to exercise the item-ID tie breaker.
fn row(id: Uuid, title: &str, kind: Kind, status: Status, parent: Option<Uuid>) -> Mutation {
    Mutation {
        id: Uuid::now_v7(),
        change: Change::Save {
            base: None,
            item: Box::new(Item {
                id,
                title: title.into(),
                kind,
                status,
                parent,
                ..Item::default()
            }),
        },
    }
}

#[test]
fn parents_are_bounded_authorized_and_cycle_free() -> Result<(), Error> {
    let (_dir, mut vault, _) = match fixture() {
        Ok(v) => v,
        Err(e) => return Err(e),
    };
    let archive = vault.personal();
    let ids: Vec<_> = (0..12).map(|_| Uuid::now_v7()).collect();
    let mut rows = Vec::new();
    for id in &ids[..7] {
        rows.push(row(
            *id,
            "Café & 50% _",
            Kind::Objective,
            Status::Active,
            None,
        ));
    }
    rows.extend([
        row(
            ids[7],
            "Café (done)",
            Kind::Objective,
            Status::Completed,
            None,
        ),
        row(ids[8], "Self", Kind::Objective, Status::Open, None),
        row(ids[9], "Child", Kind::Objective, Status::Open, Some(ids[8])),
        row(
            ids[10],
            "Descendant",
            Kind::Objective,
            Status::Open,
            Some(ids[9]),
        ),
        row(ids[11], "Ordinary item", Kind::Task, Status::Open, None),
    ]);
    match vault.commit(archive, rows, Timestamp::UNIX_EPOCH) {
        Ok(_) => {}
        Err(e) => return Err(e),
    }
    let mut lookup = Lookup {
        archive,
        chosen: Some(ids[7]),
        exclude: vec![ids[8]],
        text: String::new(),
        completed: false,
        exact_task: false,
        after: None,
        number: None,
    };
    let first = match vault.parents(&lookup) {
        Ok(page) => page,
        Err(e) => return Err(e),
    };
    assert_eq!(first.items.len(), 6);
    assert!(
        first
            .selected
            .is_some_and(|label| label.completed && label.id == ids[7])
    );
    assert!(first.next.is_some());
    lookup.after = first.next;
    let last = match vault.parents(&lookup) {
        Ok(page) => page,
        Err(e) => return Err(e),
    };
    lookup.number = Some(2);
    assert!(vault.parents(&lookup).is_err());
    lookup.after = None;
    lookup.number = Some(u32::MAX);
    let direct = match vault.parents(&lookup) {
        Ok(page) => page,
        Err(error) => return Err(error),
    };
    assert_eq!(
        direct.pagination,
        Some(sillok_core::paging::Pagination::new(7, 6, 2))
    );
    assert!(
        direct
            .items
            .iter()
            .map(|row| row.id)
            .eq(last.items.iter().map(|row| row.id))
    );
    assert_eq!(last.items.len(), 1);
    assert!(last.next.is_none());
    let mut expected = ids[..7].to_vec();
    expected.sort();
    let mut actual: Vec<_> = first
        .items
        .into_iter()
        .chain(last.items)
        .map(|label| label.id)
        .collect();
    actual.sort();
    assert_eq!(actual, expected);
    lookup.after = None;
    lookup.number = Some(1);
    lookup.completed = true;
    for (term, matches) in [
        ("CAFE\u{301} (done)", 1),
        ("50% _", 6),
        ("%x", 0),
        ("descendant", 0),
        ("Ordinary item", 0),
    ] {
        lookup.text = term.into();
        match vault.parents(&lookup) {
            Ok(page) => assert_eq!(page.items.len(), matches),
            Err(e) => return Err(e),
        }
    }
    lookup.text = ids[11].to_string();
    for allow in [false, true] {
        lookup.exact_task = allow;
        match vault.parents(&lookup) {
            Ok(page) => assert_eq!(page.items.len(), usize::from(allow)),
            Err(e) => return Err(e),
        }
    }
    lookup.text.clear();
    lookup.archive = vault.work();
    match vault.parents(&lookup) {
        Ok(page) => assert!(page.items.is_empty() && page.selected.is_none()),
        Err(e) => return Err(e),
    }
    lookup.archive = Uuid::now_v7();
    assert!(vault.parents(&lookup).is_err());
    lookup.archive = archive;
    lookup.exclude = vec![ids[0]; 129];
    assert!(vault.parents(&lookup).is_err());
    Ok(())
}
