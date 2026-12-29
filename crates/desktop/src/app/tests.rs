//! Form regression cases require no native window or notification service.

use super::gate::{Gate, Stage};
use jiff::{
    Timestamp,
    civil::{date, time},
};
use sillok_core::{
    client::Detail,
    task::{Change, Item, Reminder},
};
use sillok_forms::{
    edit::{Creation, Editor},
    schedule::RuleField,
};
use uuid::Uuid;

/// A previous value is retained only until the next observed revision is accepted.
pub(super) fn detail(title: &str, version: u128) -> Box<Detail> {
    Box::new(Detail {
        explanation: Vec::new(),
        archive: Uuid::from_u128(1),
        version: Uuid::from_u128(version),
        item: Item {
            id: Uuid::from_u128(11),
            title: title.into(),
            ..Item::default()
        },
        created: 0,
        updated: 0,
        reason: None,
        repository: None,
        revision: None,
        plan: None,
        alert_version: None,
        reminder: Reminder::default(),
        muted: false,
        children: 0,
    })
}

#[test]
fn named_fields_merge_without_losing_remote_notes() {
    let mut editor = Editor::open(
        detail("First", 1),
        date(2026, 5, 1),
        "UTC",
        time(9, 0, 0, 0),
    );
    editor.item.title = "Mine".into();
    let mut latest = detail("First", 2);
    latest.item.note = Some("Shared".into());
    assert!(editor.reconcile(latest, false));
    assert_eq!(editor.item.title, "Mine");
    assert_eq!(editor.note, "Shared");
    assert_eq!(editor.base, Some(Uuid::from_u128(2)));
    assert!(!editor.reconcile(detail("Theirs", 3), false));
    assert!(editor.conflict.is_some());
    assert_eq!(editor.item.title, "Mine");
}

#[test]
fn quiet_hours_preserve_occurrence_revision() -> Result<(), &'static str> {
    let day = date(2027, 1, 2);
    let mut original = detail("Water", 1);
    let device = Uuid::now_v7();
    let mut editor = Editor::new(
        original.archive,
        Creation::Chore,
        day,
        "UTC",
        time(9, 0, 0, 0),
    );
    let now = Timestamp::UNIX_EPOCH;
    let plan = match editor.schedule.plan(None, now, device, false) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    original.plan = Some(plan);
    original.revision = Some(Uuid::now_v7());
    original.reminder.enabled = true;
    original.alert_version = Some(Uuid::now_v7());
    editor = Editor::open(original, day, "UTC", time(9, 0, 0, 0));
    editor.schedule.quiet = true;
    editor.schedule.set(RuleField::QuietUntil, "08:00".into());
    let commands = match editor.commands(now, device, false) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(commands.len(), 1);
    assert!(matches!(
        commands.first().map(|m| &m.change),
        Some(Change::Remind { .. })
    ));
    Ok(())
}

#[test]
fn copy_requires_review_and_drops_relations() {
    let mut editor = Editor::open(detail("One", 1), date(2027, 1, 2), "UTC", time(9, 0, 0, 0));
    let old = editor.key;
    editor.item.categories.push(Uuid::now_v7());
    editor.parent = Uuid::now_v7().to_string();
    editor.duplicate(Uuid::now_v7());
    assert_ne!(old.item, editor.key.item);
    assert_eq!(editor.item.id, editor.key.item);
    assert!(editor.parent.is_empty() && editor.item.categories.is_empty());
    assert!(!editor.schedule.enabled && editor.base.is_none() && editor.dirty);
}

#[test]
fn migration_requires_rollback_review_and_kit_confirmation() {
    let mut gate = Gate {
        stage: Stage::Upgrade,
        source: Stage::Upgrade,
        ..Gate::default()
    };
    gate.password.push_str("sample passphrase for migration");
    gate.repeat.push_str(&gate.password);
    assert!(gate.ready(false).is_err());
    gate.reviewed = true;
    assert_eq!(gate.ready(false), Ok(false));
    assert!(gate.stage == Stage::Kit);
    assert!(gate.ready(false).is_err());
}

#[test]
fn escape_restores_the_filtered_list_after_global_search() {
    use super::{events::Ui, model::App};
    use sillok_core::client::{Cursor, Pane, Ref};
    let (mut app, initial) = App::new(std::sync::Arc::from(std::path::Path::new("unused")));
    drop(initial);
    let key = Ref {
        archive: Uuid::from_u128(1),
        item: Uuid::from_u128(2),
    };
    app.query.archive = Some(key.archive);
    app.query.parent = Some(key);
    app.query.pane = Pane::All;
    app.query.after = Some(Cursor::Item {
        lane: 0,
        updated: 12,
        key,
    });
    app.cursors.push(None);
    app.selected = Some(key);
    app.bulk.insert(key);
    app.offset = 216.;
    let before = app.query.clone();
    drop(app.navigate(Ui::ToggleSearch(true)));
    assert_eq!(app.query.pane, Pane::Search);
    assert!(app.query.archive.is_none() && app.bulk.is_empty());
    drop(app.navigate(Ui::Search("find".into())));
    drop(app.navigate(Ui::ToggleSearch(true)));
    drop(app.back());
    assert!(app.search.is_none() && app.anchor.is_some());
    assert_eq!(before, app.query);
    assert_eq!(app.selected, Some(key));
    assert_eq!(app.cursors.number(), 2);
    assert!(app.bulk.contains(&key));
}

#[test]
fn command_filter_is_not_content() {
    use super::search::commands;
    assert_eq!(commands("> new CH").next().map(|c| c.0), Some("New chore"));
    assert_eq!(commands("> not-a-command").count(), 0);
}

#[test]
fn resumed_merge_keeps_draft_and_picks_up_an_independent_disable()
-> Result<(), Box<dyn std::error::Error>> {
    let mut first = detail("Old", 1);
    first.reminder.enabled = true;
    first.alert_version = Some(Uuid::from_u128(12));
    let mut draft = Editor::open(first, date(2026, 5, 1), "UTC", time(9, 0, 0, 0));
    draft.item.title = "My title".into();
    draft.schedule.enabled = true;
    draft.dirty = true;
    let bytes = match serde_json::to_vec(&draft) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut resumed: Editor = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut latest = detail("Their title", 2);
    latest.item.note = Some("Their notes".into());
    latest.alert_version = Some(Uuid::from_u128(13));
    latest.reminder.enabled = false;
    let (overlap, rows) = match resumed.review(latest) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(overlap && rows.iter().any(|s| s.contains("Their title")));
    assert!(rows.iter().any(|s| s.contains("Off")));
    assert_eq!(resumed.item.title, "My title");
    assert_eq!(resumed.note, "Their notes");
    assert!(!resumed.schedule.enabled);
    let commands = match resumed.commands(Timestamp::UNIX_EPOCH, Uuid::now_v7(), false) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(
        matches!(&commands[..],[one] if matches!(&one.change,Change::Save{base:Some(id),item} if *id==Uuid::from_u128(2) && item.title=="My title"))
    );
    Ok(())
}

/// A locked profile permits keyboard zoom without a preference write or access to a vault.
#[test]
fn zoom_reflows_without_a_resize_and_retains_no_prior_selection() {
    use super::events::{Message, Setting, Ui, Zoom};
    use super::model::App;
    let (mut app, initial) = App::new(std::sync::Arc::from(std::path::Path::new("unused")));
    drop(initial);
    let original = iced::Size::new(1060., 870.);
    drop(app.update(Message::Resize(original)));
    let zoom = |kind| Message::Ui(Ui::Setting(Setting::Scale(kind)));
    for _ in 0..4 {
        drop(app.update(zoom(Zoom::In)));
    }
    assert_eq!(app.size, iced::Size::new(530., 435.));
    app.preferences.archive = Some(Uuid::from_u128(1));
    drop(app.locked());
    assert_eq!(app.preferences.large, 3);
    assert!(app.preferences.archive.is_none() && !app.prefs_writing);
    drop(app.update(zoom(Zoom::Out)));
    drop(app.update(zoom(Zoom::Level(0))));
    assert_eq!(app.size, original);
    drop(app.update(zoom(Zoom::Out)));
    assert_eq!(app.size, original);
}

#[test]
fn history_mode_and_day_changes_retain_filters_and_clear_cursors() {
    use super::{events::Ui, model::App};
    use sillok_core::client::{Cursor, Pane};
    let (mut app, initial) = App::new(std::sync::Arc::from(std::path::Path::new("unused")));
    drop(initial);
    let archive = Uuid::from_u128(42);
    app.query.archive = Some(archive);
    app.query.text = "marker".into();
    let date = jiff::civil::date(2026, 11, 1);
    app.query.date = date;
    drop(app.navigate(Ui::Journal(true)));
    assert_eq!(app.query.pane, Pane::Journal);
    app.query.after = Some(Cursor::Activity {
        at: 0,
        operation: Uuid::from_u128(19),
        archive,
    });
    app.cursors.push(None);
    drop(app.navigate(Ui::Day(-1)));
    assert!(app.cursors.is_empty() && app.query.after.is_none());
    drop(app.navigate(Ui::Date(date)));
    assert_eq!(app.query.pane, Pane::Journal);
    drop(app.navigate(Ui::Journal(false)));
    assert_eq!(app.query.pane, Pane::History);
    assert_eq!(app.query.date, date);
    assert_eq!(app.query.text, "marker");
    assert_eq!(app.query.archive, Some(archive));
}

#[test]
fn gap_drill_down_keeps_the_selected_window_and_filters() {
    use super::{events::Ui, model::App};
    use sillok_core::client::{Pane, Ref};
    let (mut app, initial) = App::new(std::sync::Arc::from(std::path::Path::new("unused")));
    drop(initial);
    let end = date(2026, 12, 1);
    let key = Ref {
        archive: Uuid::from_u128(3),
        item: Uuid::from_u128(4),
    };
    app.query.pane = Pane::Insights;
    app.query.text = "breakfast".into();
    app.query.date = end;
    drop(app.navigate(Ui::Chore(Some(key))));
    assert_eq!(crate::view::library::current(&app), "Task trend");
    drop(app.navigate(Ui::Date(app.today())));
    assert_eq!(crate::view::library::current(&app), "Today");
    assert_eq!(app.query.only, Some(key));
    drop(app.navigate(Ui::Chore(Some(key))));
    assert_eq!(app.query.date, end);
    drop(app.navigate(Ui::Date(date(2026, 11, 5))));
    assert_eq!(app.query.pane, Pane::Today);
    assert_eq!(app.query.only, Some(key));
    drop(app.navigate(Ui::Chore(Some(key))));
    assert_eq!(app.query.date, end);
    assert_eq!(app.query.pane, Pane::Insights);
    drop(app.navigate(Ui::Chore(None)));
    assert!(app.query.only.is_none() && app.query.archive.is_none());
    assert_eq!(app.query.text, "breakfast");
}
