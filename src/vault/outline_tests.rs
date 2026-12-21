//! Verify disclosure, hoisting and page boundaries against the encrypted projection.
use super::work_fixtures::fixture;
use crate::error::SillokError as Error;
use jiff::Timestamp;
use sillok_core::{
    client::{Mutation, Pane, Query, Ref},
    outline::{Branch, CHILDREN, MAX_BRANCHES, Outline},
    task::{Change, Item, Status},
};
use uuid::Uuid;

#[path = "outline_day_tests.rs"]
mod day;
#[path = "outline_filter_tests.rs"]
mod filters;
#[path = "outline_path_tests.rs"]
mod paths;

/// Use the same timestamps and IDs in different archives to exercise both tie breakers.
fn row(
    id: Uuid,
    title: &str,
    parent: Option<Uuid>,
    done: bool,
    category: Option<Uuid>,
) -> Mutation {
    Mutation {
        id: Uuid::now_v7(),
        change: Change::Save {
            base: None,
            item: Box::new(Item {
                id,
                title: title.into(),
                parent,
                status: if done {
                    Status::Completed
                } else {
                    Status::Open
                },
                categories: category.into_iter().collect(),
                ..Item::default()
            }),
        },
    }
}

fn all() -> Query {
    let mut query = Query::today(jiff::civil::date(2026, 12, 21), "UTC".into());
    query.pane = Pane::All;
    query.number = Some(1);
    query.outline = Some(Outline::default());
    query
}

#[test]
fn pages_count_roots_and_disclose_only_reachable_children() -> Result<(), Error> {
    let (_dir, mut vault, _) = match fixture() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let archive = vault.personal();
    let root = Uuid::now_v7();
    let children = (0..CHILDREN + 1)
        .map(|_| Uuid::now_v7())
        .collect::<Vec<_>>();
    let leaf = Uuid::now_v7();
    let other = Uuid::now_v7();
    let now = Timestamp::UNIX_EPOCH;
    let mut rows = vec![row(root, "Project", None, false, None)];
    for child in &children {
        rows.push(row(*child, "Step", Some(root), false, None));
    }
    rows.push(row(leaf, "Nested", Some(children[0]), false, None));
    rows.push(row(other, "Independent", None, false, None));
    if let Err(error) = vault.commit(archive, rows, now) {
        return Err(error);
    }
    let mut query = all();
    query.limit = 1;
    let first = match vault.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(first.items.len(), 1);
    assert_eq!(first.items[0].key.item, root);
    assert_eq!(first.pagination.map(|p| (p.total, p.pages)), Some((2, 2)));
    assert!(
        first.items[0]
            .node
            .is_some_and(|n| n.children == u32::from(CHILDREN) + 1 && n.page.is_none())
    );
    let open = |item, number| Branch {
        key: Ref { archive, item },
        number,
    };
    let outer = open(root, 1);
    let inner = open(children[0], 1);
    query.outline = Some(Outline {
        preview: false,
        expanded: vec![inner, outer],
    });
    let full = match vault.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(full.next, first.next);
    assert_eq!(full.pagination, first.pagination);
    assert_eq!(full.items.len(), 2 + usize::from(CHILDREN));
    assert_eq!(full.items[2].key.item, leaf);
    assert!(
        full.items
            .iter()
            .take(4)
            .filter_map(|c| c.node.map(|n| n.depth))
            .eq([0, 1, 2, 1])
    );
    assert!(
        full.items
            .iter()
            .take(4)
            .filter_map(|c| c.node.map(|n| n.continuations))
            .eq([0, 1, 1, 1])
    );
    assert_eq!(
        full.items
            .last()
            .and_then(|c| c.node)
            .map(|n| n.continuations),
        Some(0)
    );
    assert_eq!(
        full.items[0].node.and_then(|n| n.page).map(|p| p.pages),
        Some(2)
    );
    query.outline = Some(Outline {
        preview: false,
        expanded: vec![open(root, u32::MAX), inner],
    });
    let last = match vault.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(last.items.len(), 2);
    assert_eq!(last.items[1].key.item, children[usize::from(CHILDREN)]);
    assert_eq!(
        last.items[0].node.and_then(|n| n.page).map(|p| p.number),
        Some(2)
    );
    for (number, after) in [(Some(2), None), (None, first.next)] {
        query.number = number;
        query.after = after;
        match vault.page(&query, now) {
            Ok(page) => assert!(page.items.iter().map(|c| c.key.item).eq([other])),
            Err(error) => return Err(error),
        }
    }
    query = all();
    for expanded in [
        vec![inner, inner],
        vec![open(root, 0)],
        vec![outer; MAX_BRANCHES + 1],
    ] {
        query.outline = Some(Outline {
            preview: false,
            expanded,
        });
        assert!(vault.page(&query, now).is_err());
    }
    query.pane = Pane::Upcoming;
    query.outline = Some(Outline::default());
    assert!(vault.page(&query, now).is_err());
    Ok(())
}
