//! Verify disclosure, hoisting and page boundaries against the encrypted projection.
use super::work_fixtures::fixture;
use crate::error::SillokError as Error;
use jiff::Timestamp;
use sillok_core::{
    client::{Mutation, Pane, Query, Ref},
    outline::{Branch, CHILDREN, MAX_BRANCHES, Outline},
    task::{Category, Change, Item, Label, Status},
};
use uuid::Uuid;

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
    assert_eq!(
        full.items[0].node.and_then(|n| n.page).map(|p| p.pages),
        Some(2)
    );
    query.outline = Some(Outline {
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
        query.outline = Some(Outline { expanded });
        assert!(vault.page(&query, now).is_err());
    }
    query.pane = Pane::Today;
    query.outline = Some(Outline::default());
    assert!(vault.page(&query, now).is_err());
    Ok(())
}

#[test]
fn filtered_parents_never_hide_matching_tasks_or_leak_across_archives() -> Result<(), Error> {
    let (_dir, mut vault, _) = match fixture() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let now = Timestamp::UNIX_EPOCH;
    let archive = vault.personal();
    let second = match vault.add_archive("Studio", true) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let id = Uuid::now_v7();
    let parent = Uuid::now_v7();
    let child = Uuid::now_v7();
    let nested = Uuid::now_v7();
    let hidden = Uuid::now_v7();
    for (a, title) in [(archive, "Home"), (second, "Studio")] {
        let name = match Label::try_new("Reading") {
            Ok(value) => value,
            Err(_) => return Err(sillok_core::Error::Reference.into()),
        };
        let group = Mutation {
            id: Uuid::now_v7(),
            change: Change::Group {
                base: None,
                category: Category {
                    id,
                    name,
                    position: 0,
                    icon: String::new(),
                    parent: None,
                    accent: None,
                },
            },
        };
        let rows = vec![
            group,
            row(parent, title, None, true, None),
            row(child, "Read", Some(parent), false, Some(id)),
            row(nested, "Review", Some(child), false, Some(id)),
            row(hidden, "Other", Some(child), false, None),
        ];
        if let Err(error) = vault.commit(a, rows, now) {
            return Err(error);
        }
    }
    let mut query = all();
    query.outline = Some(Outline {
        expanded: vec![Branch {
            key: Ref {
                archive,
                item: child,
            },
            number: 1,
        }],
    });
    let active = match vault.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(active.items.len(), 4);
    for c in active.items.iter().filter(|row| row.key.item == child) {
        let local = c.key.archive == archive;
        assert_eq!(
            c.parent_title.as_deref(),
            Some(if local { "Home" } else { "Studio" })
        );
        assert!(
            c.node
                .is_some_and(|n| n.depth == 0 && n.children == 2 && n.page.is_some() == local)
        );
    }
    assert!(
        active
            .items
            .iter()
            .filter(|row| row.key.item != child)
            .all(|c| c.key.archive == archive)
    );
    query.archive = Some(archive);
    query.pane = Pane::History;
    match vault.page(&query, now) {
        Ok(page) => assert!(page.items.iter().map(|c| c.key.item).eq([parent])),
        Err(error) => return Err(error),
    }
    query.category = Some(id);
    match vault.page(&query, now) {
        Ok(page) => {
            assert!(page.items.iter().map(|c| c.key.item).eq([child, nested]));
            assert!(page.items[0].node.is_some_and(|n| n.children == 1));
        }
        Err(error) => return Err(error),
    }
    query.outline = None;
    query.category = None;
    query.pane = Pane::Search;
    query.text = "Review".into();
    match vault.page(&query, now) {
        Ok(page) => {
            assert_eq!(page.items.len(), 1);
            assert_eq!(page.items[0].parent_title.as_deref(), Some("Read"));
            assert!(page.items[0].node.is_none());
        }
        Err(error) => return Err(error),
    }
    Ok(())
}
