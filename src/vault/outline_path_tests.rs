//! A checked parent remains a path to open work, with no mutation of its own status.
use super::*;
use crate::vault::profile::Vault;
use sillok_core::client::Page;

/// All mutations share an instant to force deterministic ID tie breaks.
fn page(vault: &Vault, query: &Query) -> Result<Page, Error> {
    vault.page(query, Timestamp::UNIX_EPOCH)
}

#[test]
fn paths_survive_completion_until_the_last_open_leaf_and_return_on_reopen() -> Result<(), Error> {
    let (_dir, mut vault, _) = match fixture() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let archive = vault.personal();
    let [top, middle, first, second, side, done] = std::array::from_fn(|_| Uuid::now_v7());
    let items = vec![
        row(top, "Garden", None, true, None),
        row(middle, "Plan", Some(top), true, None),
        row(first, "Seeds", Some(middle), false, None),
        row(second, "Measure", Some(middle), false, None),
        row(side, "Soil", Some(top), false, None),
        row(done, "Already finished", Some(top), true, None),
    ];
    if let Err(error) = vault.commit(archive, items, Timestamp::UNIX_EPOCH) {
        return Err(error);
    }
    let mut query = all();
    query.limit = 1;
    query.outline = Some(Outline {
        preview: false,
        expanded: [top, middle]
            .into_iter()
            .map(|item| Branch {
                key: Ref { archive, item },
                number: 1,
            })
            .collect(),
    });
    let initial = match page(&vault, &query) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(initial.pagination.map(|p| p.total), Some(1));
    assert!(
        initial
            .items
            .iter()
            .map(|c| c.key.item)
            .eq([top, middle, first, second, side])
    );
    let paths = |p: &Page| {
        p.items
            .iter()
            .filter_map(|c| {
                c.node
                    .map(|n| (n.depth, n.continuations, n.children, c.completed))
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        paths(&initial),
        [
            (0, 0, 2, true),
            (1, 1, 2, true),
            (2, 3, 0, false),
            (2, 1, 0, false),
            (1, 0, 0, false)
        ]
    );
    let change = |vault: &mut Vault, item, parent, base, done| {
        let mut update = row(item, "Task", Some(parent), done, None);
        if let Change::Save { base: version, .. } = &mut update.change {
            *version = Some(base);
        }
        let next = update.id;
        match vault.commit(archive, vec![update], Timestamp::UNIX_EPOCH) {
            Ok(_) => Ok(next),
            Err(error) => Err(error),
        }
    };
    for card in &initial.items[2..4] {
        if let Err(error) = change(&mut vault, card.key.item, middle, card.version, true) {
            return Err(error);
        }
    }
    let remaining = match page(&vault, &query) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(remaining.items.iter().map(|c| c.key.item).eq([top, side]));
    assert_eq!(paths(&remaining), [(0, 0, 1, true), (1, 0, 0, false)]);
    let version = match change(&mut vault, side, top, initial.items[4].version, true) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match page(&vault, &query) {
        Ok(done) => {
            assert!(done.items.is_empty());
            assert_eq!(done.pagination.map(|p| p.total), Some(0));
        }
        Err(error) => return Err(error),
    }
    query.pane = Pane::History;
    match page(&vault, &query) {
        Ok(history) => {
            assert_eq!(history.items.len(), 6);
            assert!(history.items.iter().all(|c| c.completed));
        }
        Err(error) => return Err(error),
    }
    if let Err(error) = change(&mut vault, side, top, version, false) {
        return Err(error);
    }
    query.pane = Pane::All;
    query.limit = 48;
    query.outline = None;
    match page(&vault, &query) {
        Ok(flat) => {
            assert_eq!(flat.items.len(), 2);
            assert!(
                flat.items
                    .iter()
                    .any(|c| c.key.item == top && c.completed && c.node.is_none())
            );
        }
        Err(error) => return Err(error),
    }
    Ok(())
}

#[test]
fn completed_ancestors_never_jump_between_archives_or_across_trash() -> Result<(), Error> {
    let (_dir, mut vault, _) = match fixture() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let [top, middle, leaf] = std::array::from_fn(|_| Uuid::now_v7());
    let mut query = all();
    let archive = vault.personal();
    let intermediate = row(middle, "Middle", Some(top), true, None);
    let version = intermediate.id;
    for (scope, rows) in [
        (
            vault.work(),
            vec![
                row(top, "Unrelated", None, true, None),
                row(middle, "Closed", Some(top), true, None),
            ],
        ),
        (
            archive,
            vec![
                row(top, "Home", None, true, None),
                intermediate,
                row(leaf, "Still open", Some(middle), false, None),
            ],
        ),
    ] {
        if let Err(error) = vault.commit(scope, rows, Timestamp::UNIX_EPOCH) {
            return Err(error);
        }
    }
    match page(&vault, &query) {
        Ok(value) => assert!(
            value
                .items
                .iter()
                .map(|c| c.key)
                .eq([Ref { archive, item: top }])
        ),
        Err(error) => return Err(error),
    }
    let remove = Mutation {
        id: Uuid::now_v7(),
        change: Change::Trash {
            item: middle,
            base: version,
            reason: "Removed".into(),
        },
    };
    if let Err(error) = vault.commit(archive, vec![remove], Timestamp::UNIX_EPOCH) {
        return Err(error);
    }
    query.archive = Some(archive);
    match page(&vault, &query) {
        Ok(value) => {
            assert!(value.items.iter().map(|c| c.key.item).eq([leaf]));
            assert!(
                value.items[0]
                    .node
                    .is_some_and(|n| n.depth == 0 && n.continuations == 0)
            );
        }
        Err(error) => return Err(error),
    }
    Ok(())
}
