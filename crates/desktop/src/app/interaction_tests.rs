//! Navigation and editing invariants exercised without a window, timer or helper.
use super::{
    dates::{Pick, Target, leading, step},
    events::{Panel, Ui},
    model::App,
};
use iced::widget::text_editor::{Action, Edit};
use jiff::civil::{date, time};
use sillok_core::client::{Cursor, Page, Pane, Ref};
use sillok_forms::edit::{Creation, Editor};
use std::{path::Path, sync::Arc};
use uuid::Uuid;

/// Construct an inert application. Do not touch the user's running session.
fn fixture() -> App {
    let (app, initial) = App::new(Arc::from(Path::new("unused")));
    drop(initial);
    app
}

#[test]
fn month_navigation_preserves_the_selected_day_until_acceptance() {
    let mut app = fixture();
    let january = date(2028, 1, 31);
    let february = date(2028, 2, 29);
    app.query.date = january;
    assert_eq!(leading(january, false), 0);
    assert_eq!(leading(january, true), 1);
    assert_eq!(leading(february, false), 1);
    assert_eq!(step(february, 1), Some(date(2028, 3, 1)));
    assert_eq!(step(date(2028, 1, 1), -1), Some(date(2027, 12, 31)));
    drop(app.date_input(Ui::Calendar(Pick::Show(Target::Agenda))));
    drop(app.date_input(Ui::Next));
    assert_eq!(app.calendar.map(|c| c.focus), Some(february));
    assert_eq!(app.calendar.and_then(|c| c.selected), Some(january));
    drop(app.date_input(Ui::Focus(-1)));
    assert_eq!(app.calendar.map(|c| c.focus), Some(date(2028, 2, 22)));
    drop(app.date_input(Ui::Back));
    assert_eq!(app.query.date, january);
    assert!(app.calendar.is_none());
    drop(app.date_input(Ui::Calendar(Pick::Show(Target::Agenda))));
    drop(app.date_input(Ui::Calendar(Pick::Move(1))));
    drop(app.date_input(Ui::OpenFocused));
    assert_eq!(app.query.date, date(2028, 2, 1));
    assert!(app.calendar.is_none());
}

#[test]
fn bulk_picker_clears_the_due_date_without_navigating_the_agenda() {
    let mut app = fixture();
    app.panel = Panel::Bulk;
    app.bulk_date = "2027-12-26".into();
    let original = app.query.date;
    drop(app.date_input(Ui::Calendar(Pick::Show(Target::Bulk))));
    assert_eq!(app.calendar.map(|c| c.focus), Some(date(2027, 12, 26)));
    drop(app.date_input(Ui::Calendar(Pick::Clear)));
    assert!(app.bulk_date.is_empty());
    assert_eq!(app.query.date, original);
}

#[test]
fn body_round_trips_line_breaks_unicode_and_rejects_oversize_paste() {
    let mut app = fixture();
    app.panel = Panel::Editor;
    app.editor = Some(Box::new(Editor::new(
        Uuid::from_u128(7),
        Creation::Task,
        date(2027, 9, 8),
        "UTC",
        time(9, 0, 0, 0),
    )));
    app.load_fields();
    let sample = "One\n\n한글 📆";
    let paste = |text: String| Action::Edit(Edit::Paste(Arc::new(text)));
    drop(app.edit_body(paste(sample.into())));
    assert_eq!(
        app.editor.as_ref().map(|form| form.note.as_str()),
        Some(sample)
    );
    assert!(app.editor.as_ref().is_some_and(|form| form.dirty));
    app.load_fields();
    assert_eq!(app.body.text(), sample);
    drop(app.edit_body(paste("한".repeat(2048))));
    assert_eq!(app.body.text(), sample);
    drop(app.edit_body(paste("bad\0body".into())));
    assert_eq!(app.body.text(), sample);
    app.editor = None;
    app.load_fields();
    assert!(app.body.text().is_empty());
}

#[test]
fn cursor_changes_require_a_loaded_unobstructed_list() {
    let mut app = fixture();
    let key = Ref {
        archive: Uuid::from_u128(1),
        item: Uuid::from_u128(2),
    };
    let next = Cursor::Item {
        lane: 0,
        updated: 77,
        key,
    };
    app.query.pane = Pane::All;
    app.query.limit = 48;
    assert!(!app.turn(&Ui::Next));
    app.page = Some(Page {
        pagination: None,
        empty: None,
        compact: None,
        refresh_ms: None,
        travel: None,
        generation: 0,
        items: Vec::new(),
        next: Some(next),
        pending: 0,
        conflicts: 0,
        last_sync: None,
        destinations: 0,
        timeline: Vec::new(),
        condensed: false,
    });
    app.loading = true;
    assert!(!app.turn(&Ui::Next));
    app.loading = false;
    app.bulk.insert(key);
    assert!(!app.turn(&Ui::PageSize(16)));
    app.bulk.clear();
    assert!(app.turn(&Ui::Next));
    assert!(!app.turn(&Ui::Next));
    assert_eq!(app.query.after, Some(next));
    assert_eq!(app.cursors.number(), 2);
    assert!(app.turn(&Ui::Previous));
    assert_eq!(app.query.after, None);
    assert!(!app.turn(&Ui::Previous));
    assert!(app.turn(&Ui::Next));
    assert!(!app.turn(&Ui::PageSize(0)));
    assert!(app.turn(&Ui::PageSize(16)));
    assert_eq!(app.query.limit, 16);
    assert_eq!(app.query.after, None);
    assert_eq!(app.cursors.number(), 1);
    if let Some(page) = &mut app.page {
        page.pagination = Some(sillok_core::paging::Pagination::new(14729, 16, 1));
    }
    app.cache.loaded(&app.query, 0, app.now);
    app.page_input = "921".into();
    assert!(app.turn(&Ui::JumpPage(921)));
    assert_eq!(app.query.number, Some(921));
    assert!(app.page_input.is_empty());
    assert!(app.query.after.is_none());
    app.cache.restore_page(&mut app.query);
    assert!(app.query.number.is_none());
    app.busy = true;
    assert!(!app.turn(&Ui::JumpPage(4)));
    app.busy = false;
    app.chore_index = 9;
    assert_eq!(app.chore_page(0), 0);
    assert_eq!(app.chore_page(13), 2);
    assert_eq!(app.chore_page(12), 1);
}

/// Screen privacy clears rendered state but subscribes for OS unlock. Manual lock never subscribes.
#[test]
fn screen_unlock_wait_is_bound_to_the_cleared_window() {
    use super::{gate::Stage, jobs::Job};
    let mut app = fixture();
    let epoch = app.epoch;
    let error = sillok::error::SillokError::operation("screen_locked", "Hidden");
    drop(app.rejected(Job::Inspect, error));
    assert_eq!(app.epoch, epoch + 1);
    assert!(app.session.is_none() && app.gate.stage == Stage::Inspect);
    drop(app.locked());
    assert!(app.gate.stage == Stage::Unlock && !app.gate.password_only);
    assert_eq!(app.epoch, epoch + 2);
}

/// An OS refusal must never change the user's choice for the next password unlock.
#[test]
fn unavailable_device_key_preserves_unlock_preference() {
    use super::jobs::Job;
    for password_only in [false, true] {
        let mut app = fixture();
        app.gate.password_only = password_only;
        drop(app.rejected(
            Job::Unlock,
            sillok::error::SillokError::operation("credential_unavailable", "Unavailable"),
        ));
        assert_eq!(app.gate.password_only, password_only);
    }
}

/// An old wrapper needs a password, even when the OS credential store is open.
#[cfg(target_os = "linux")]
#[test]
fn untimed_wrapper_never_offers_a_device_retry() -> std::io::Result<()> {
    use super::gate::{Gate, Saved, Stage};
    let directory = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let path = directory.path().join("vault");
    assert!(Saved::inspect(&path) == Saved::None);
    let sidecar = sillok::storage::path::with_suffix(&path, ".trusted");
    if let Err(error) = std::fs::write(sidecar, br#"{"nonce":[0],"data":[]}"#) {
        return Err(error);
    }
    let mut gate = Gate {
        stage: Stage::Unlock,
        saved: Saved::inspect(&path),
        ..Gate::default()
    };
    assert!(gate.saved == Saved::PasswordRequired);
    assert!(gate.ready(true).is_err());
    gate.saved = Saved::Retry;
    assert_eq!(gate.ready(true), Ok(true));
    gate.password.push_str("sample");
    assert!(gate.ready(true).is_err());
    assert_eq!(gate.ready(false), Ok(true));
    Ok(())
}
