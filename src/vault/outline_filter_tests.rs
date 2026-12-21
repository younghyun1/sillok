//! Archive and category boundaries take precedence over the parent path.
use super::*;
use sillok_core::task::{Category, Label};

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
        preview: false,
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
    assert_eq!(active.items.len(), 2);
    assert!(
        active.items.iter().all(|c| c.key.item == parent
            && c.completed
            && c.node.is_some_and(|n| n.children == 1))
    );
    query.outline = Some(Outline {
        preview: false,
        expanded: [parent, child]
            .into_iter()
            .map(|item| Branch {
                key: Ref { archive, item },
                number: 1,
            })
            .collect(),
    });
    let active = match vault.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(active.items.len(), 5);
    for c in active.items.iter().filter(|row| row.key.item == child) {
        assert_eq!(c.parent_title, None);
        assert!(
            c.node
                .is_some_and(|n| n.depth == 1 && n.children == 2 && n.page.is_some())
        );
    }
    assert!(
        active
            .items
            .iter()
            .filter(|row| row.key.item != parent)
            .all(|c| c.key.archive == archive)
    );
    query.archive = Some(archive);
    query.outline = Some(Outline {
        preview: false,
        expanded: vec![Branch {
            key: Ref {
                archive,
                item: child,
            },
            number: 1,
        }],
    });
    query.category = Some(id);
    match vault.page(&query, now) {
        Ok(page) => {
            assert!(page.items.iter().map(|c| c.key.item).eq([child, nested]));
            assert_eq!(page.items[0].parent_title.as_deref(), Some("Home"));
            assert!(
                page.items[0]
                    .node
                    .is_some_and(|n| n.depth == 0 && n.children == 1)
            );
        }
        Err(error) => return Err(error),
    }
    query.category = None;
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
