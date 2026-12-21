//! The day shows timed occurrences, then only today's eligible task branches.
use super::*;
use jiff::civil::date;
use sillok_core::{
    policy::Assignment,
    schedule::rule::{Cadence, Rule},
    task::Plan,
};

/// Compare deadline order against a deliberately different primary key order.
fn dated(id: Uuid, parent: Option<Uuid>, day: i8) -> Mutation {
    let mut change = row(id, "Dated", parent, false, None);
    if let Change::Save { item, .. } = &mut change.change {
        item.due = Some(date(1970, 1, day));
    }
    change
}

#[test]
fn day_branch_promotes_its_earliest_open_deadline_and_pages_by_roots() -> Result<(), Error> {
    let (_dir, mut vault, _) = match fixture() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let archive = vault.personal();
    let now = match Timestamp::from_second(86400) {
        Ok(value) => value,
        Err(_) => return Err(sillok_core::Error::Reference.into()),
    };
    let [flex, today, top, mid, later, last, hidden, due] = std::array::from_fn(|_| Uuid::now_v7());
    let items = vec![
        row(flex, "Any time", None, false, None),
        dated(today, None, 2),
        row(top, "Finished project", None, true, None),
        row(mid, "Finished parent", Some(top), true, None),
        dated(later, Some(top), 3),
        row(
            last,
            "Eligible child of future parent",
            Some(later),
            false,
            None,
        ),
        row(hidden, "Finished leaf", Some(top), true, None),
        dated(due, Some(mid), 1),
    ];
    if let Err(error) = vault.commit(archive, items, now) {
        return Err(error);
    }
    let mut query = Query::today(date(1970, 1, 2), "UTC".into());
    query.outline = Some(Outline::initial(Pane::Today));
    query.limit = 1;
    query.number = Some(1);
    let initial = match vault.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(initial.pagination.map(|v| v.total), Some(4));
    assert!(initial.items.iter().map(|r| r.key.item).eq([top, mid]));
    assert_eq!(initial.items[0].section.as_deref(), Some("Overdue"));
    assert_eq!(initial.items[0].due, None);
    assert!(
        initial.items[1]
            .node
            .is_some_and(|n| n.depth == 1 && n.children == 1)
    );
    let branch = |item| Branch {
        key: Ref { archive, item },
        number: 1,
    };
    query.outline = Some(Outline {
        expanded: vec![branch(top), branch(mid)],
        preview: false,
    });
    let expanded = match vault.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(
        expanded
            .items
            .iter()
            .map(|r| r.key.item)
            .eq([top, mid, due])
    );
    assert_eq!(expanded.next, initial.next);
    query.outline = Some(Outline::default());
    let mut after = None;
    for (index, (item, section)) in [
        (top, "Overdue"),
        (today, "Now"),
        (flex, "Any time"),
        (last, "Any time"),
    ]
    .into_iter()
    .enumerate()
    {
        query.number = Some(index as u32 + 1);
        let by_number = match vault.page(&query, now) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        query.number = None;
        query.after = after;
        let by_cursor = match vault.page(&query, now) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        for page in [&by_cursor, &by_number] {
            assert!(page.items.iter().map(|r| r.key.item).eq([item]));
            assert_eq!(page.items[0].section.as_deref(), Some(section));
        }
        after = by_cursor.next;
        query.after = None;
    }
    assert!(after.is_none());
    Ok(())
}

#[test]
fn a_collapsed_parent_cannot_hide_an_alarm_or_its_timeline_entry() -> Result<(), Error> {
    let (_dir, mut vault, _) = match fixture() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let archive = vault.personal();
    let [parent, chore, subtask, leaf] = std::array::from_fn(|_| Uuid::now_v7());
    let day = date(1970, 1, 1);
    let schedule = Mutation {
        id: Uuid::now_v7(),
        change: Change::Schedule {
            item: chore,
            base: None,
            plan: Some(Box::new(Plan {
                rule: Rule::new(day.at(11, 0, 0, 0), "UTC".into(), Cadence::Once),
                assignment: Assignment::Anyone,
                measure: None,
                from: Timestamp::UNIX_EPOCH,
                follow_device: None,
            })),
        },
    };
    let items = vec![
        row(parent, "Project", None, false, None),
        row(chore, "Alarm", Some(parent), false, None),
        schedule,
        row(subtask, "Normal child", Some(parent), false, None),
        row(leaf, "Child of a reminder", Some(chore), false, None),
    ];
    if let Err(error) = vault.commit(archive, items, Timestamp::UNIX_EPOCH) {
        return Err(error);
    }
    let mut query = Query::today(day, "UTC".into());
    query.number = Some(1);
    for preview in [true, false] {
        query.outline = Some(Outline {
            expanded: Vec::new(),
            preview,
        });
        let page = match vault.page(&query, Timestamp::UNIX_EPOCH) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(page.pagination.map(|p| p.total), Some(3));
        assert_eq!(page.items.len(), 3 + usize::from(preview));
        assert_eq!(page.items[0].key.item, chore);
        assert!(page.items[0].node.is_some_and(|n| n.children == 0));
        assert!(page.items[0].next.is_some());
        assert!(page.timeline.iter().any(|t| t.key.item == chore));
        assert!(page.items.iter().any(|row| row.key.item == leaf));
        assert_eq!(
            page.items.iter().any(|row| row.key.item == subtask),
            preview
        );
    }
    Ok(())
}

#[test]
fn preview_is_bounded_and_never_combined_with_explicit_expansion() -> Result<(), Error> {
    let (_dir, mut vault, _) = match fixture() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut items = Vec::new();
    for _ in 0..6 {
        let root = Uuid::now_v7();
        items.push(row(root, "Parent", None, false, None));
        for _ in 0..10 {
            items.push(row(Uuid::now_v7(), "Child", Some(root), false, None));
        }
    }
    if let Err(error) = vault.commit(vault.personal(), items, Timestamp::UNIX_EPOCH) {
        return Err(error);
    }
    let mut query = Query::today(date(1970, 1, 1), "UTC".into());
    query.outline = Some(Outline::initial(Pane::Today));
    let page = match vault.page(&query, Timestamp::UNIX_EPOCH) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(page.items.len(), 6 + 3 * usize::from(CHILDREN));
    assert_eq!(
        page.items
            .iter()
            .filter(|r| r.node.is_some_and(|n| n.page.is_some()))
            .count(),
        3
    );
    query.outline = Some(Outline {
        preview: true,
        expanded: vec![Branch {
            key: page.items[0].key,
            number: 1,
        }],
    });
    assert!(vault.page(&query, Timestamp::UNIX_EPOCH).is_err());
    Ok(())
}
