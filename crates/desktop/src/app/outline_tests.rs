//! Inert pages exercise the same disclosure and scroll calculations as the visible list.
use super::{Action, App, Panel, edited};
use crate::app::viewport::{self, PAGER};
use sillok_core::{
    client::{Card, Page, Pane, Ref},
    outline::{Branch, CHILDREN, Node},
    paging::Pagination,
    task::Status,
};
use std::{path::Path, sync::Arc};
use uuid::Uuid;

/// A synthetic card has no dependency on the system clock or an unlocked helper.
fn item(id: u128, parent: Option<u128>, depth: u8, children: u32) -> Card {
    Card {
        section: None,
        agenda_rank: None,
        key: Ref {
            archive: Uuid::nil(),
            item: Uuid::from_u128(id),
        },
        version: Uuid::nil(),
        title: id.to_string(),
        icon: String::new(),
        accent: None,
        due: None,
        parent: parent.map(Uuid::from_u128),
        parent_title: None,
        node: Some(Node {
            depth,
            children,
            continuations: 0,
            page: (children > 0).then(|| Pagination::new(children, CHILDREN, 1)),
        }),
        objective: children > 0,
        completed: false,
        status: Status::Open,
        trashed: false,
        recurring: false,
        scheduled: false,
        amount: 1,
        editable: true,
        next: None,
        updated: 0,
        alert: false,
        muted: false,
        early: 0,
        summary: Default::default(),
    }
}

fn fixture(items: Vec<Card>) -> App {
    let (mut app, initial) = App::new(Arc::from(Path::new("unused")));
    drop(initial);
    app.panel = Panel::Main;
    app.loading = false;
    app.busy = false;
    app.query.pane = Pane::All;
    app.align_outline();
    app.page = Some(Page {
        pagination: Some(Pagination::new(2, 16, 1)),
        empty: None,
        compact: None,
        refresh_ms: None,
        travel: None,
        generation: 0,
        items,
        next: None,
        pending: 0,
        conflicts: 0,
        last_sync: None,
        destinations: 0,
        timeline: Vec::new(),
        condensed: false,
    });
    app
}

#[test]
fn folding_and_repaging_remove_only_the_affected_descendants() {
    let rows = [
        item(1, None, 0, 9),
        item(2, Some(1), 1, 1),
        item(3, Some(2), 2, 0),
        item(4, None, 0, 1),
        item(5, Some(4), 1, 0),
    ];
    let next = Branch {
        key: rows[3].key,
        number: 1,
    };
    assert_eq!(edited(&rows, 0, None).map(|o| o.expanded), Some(vec![next]));
    assert_eq!(
        edited(&rows, 0, Some(2)).map(|o| o.expanded),
        Some(vec![
            Branch {
                key: rows[0].key,
                number: 2
            },
            next
        ])
    );
    assert!(edited(&rows, 2, Some(1)).is_none());
    assert!(edited(&rows, 0, Some(1)).is_none());
}

#[test]
fn arrow_keys_follow_visible_parents_and_skip_the_branch_pager() -> Result<(), &'static str> {
    let parent = item(1, None, 0, 9);
    let child = item(2, Some(1), 1, 0);
    let (start, target) = (parent.key, child.key);
    let mut app = fixture(vec![parent, child]);
    let Some(page) = &app.page else {
        return Err("Missing outline fixture");
    };
    let position = 52. + PAGER;
    assert_eq!(viewport::top(page, 52., 1), position);
    assert_eq!(viewport::at(page, 52., position - 1.), 0);
    assert_eq!(viewport::at(page, 52., position), 1);
    app.selected = Some(start);
    drop(app.outline(Action::Walk(true)));
    assert_eq!(app.selected, Some(target));
    drop(app.outline(Action::Walk(false)));
    assert_eq!(app.selected, Some(start));
    app.preferences.flat_list = true;
    app.align_outline();
    assert!(app.query.outline.is_none());
    app.preferences.flat_list = false;
    app.query.pane = Pane::History;
    app.align_outline();
    assert!(app.query.outline.is_some());
    app.query.text.push('a');
    app.align_outline();
    assert!(app.query.outline.is_none());
    Ok(())
}

#[test]
fn today_has_its_own_layout_and_keeps_an_explicit_collapse() {
    let mut app = fixture(vec![item(1, None, 0, 1), item(2, Some(1), 1, 0)]);
    app.preferences.flat_list = true;
    app.query.pane = Pane::Today;
    app.first_page();
    app.align_outline();
    assert!(app.query.outline.as_ref().is_some_and(|o| o.preview));
    drop(app.outline(Action::CollapseAll));
    app.align_outline();
    assert!(
        app.query
            .outline
            .as_ref()
            .is_some_and(|o| !o.preview && o.expanded.is_empty())
    );
    app.preferences.flat_today = true;
    app.align_outline();
    assert!(app.query.outline.is_none());
    app.preferences.flat_list = false;
    app.query.pane = Pane::All;
    app.first_page();
    app.align_outline();
    assert!(app.query.outline.as_ref().is_some_and(|o| !o.preview));
}

/// Switching settings sections must leave the current task page untouched.
#[test]
fn settings_sections_are_local_to_the_open_window() {
    use crate::app::{events::Setting, preferences::Section};
    let mut app = fixture(vec![]);
    app.query.number = Some(2);
    app.panel = Panel::Settings;
    for section in Section::ALL {
        drop(app.setting(Setting::Section(section)));
        if section == Section::Account {
            assert!(app.panel == Panel::Share);
        } else {
            assert!(app.panel == Panel::Settings);
            assert_eq!(app.settings_section, section);
        }
        assert_eq!(app.query.number, Some(2));
    }
}

#[test]
fn a_range_crossing_the_bulk_limit_never_partially_applies() {
    let mut app = fixture((1..=129).map(|id| item(id, None, 0, 0)).collect());
    let key = |id| Ref {
        archive: Uuid::nil(),
        item: Uuid::from_u128(id),
    };
    app.select(key(1), false);
    app.select(key(129), true);
    assert_eq!(app.bulk.len(), 1);
    assert!(app.error.is_some());
    app.select(key(128), true);
    assert_eq!(app.bulk.len(), 128);
    app.select(key(129), false);
    assert!(!app.bulk.contains(&key(129)));
    app.select(key(128), false);
    assert_eq!(app.bulk.len(), 127);
}
