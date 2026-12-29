//! Deliver helper replies without opening a window or writing a real draft.

use super::{
    events::Panel,
    jobs::{Job, Payload},
    model::App,
    tests::detail,
};
use jiff::civil::{date, time};
use sillok::local::api::Reply;
use sillok_core::client::{Detail, Ref};
use sillok_forms::edit::{Editor, Field};
use std::{path::Path, sync::Arc};
use uuid::Uuid;

/// Start at the point where the encrypted draft has been read into the editor.
fn draft() -> (App, Ref) {
    let (mut app, initial) = App::new(Arc::from(Path::new("unused")));
    drop(initial);
    let mut form = Editor::open(detail("Old", 1), date(2026, 5, 1), "UTC", time(9, 0, 0, 0));
    form.input(Field::Title, "Mine".into());
    let key = form.key;
    app.editor = Some(Box::new(form));
    app.draft_available = true;
    app.load_fields();
    (app, key)
}

/// Simulate the subsequent detail lookup with a specific observed revision.
fn deliver(app: &mut App, job: Job, latest: Box<Detail>) {
    drop(app.receive(job, Ok(Payload::Reply(Box::new(Reply::Detail(latest))))));
}

#[test]
fn unchanged_restore_is_silent_and_does_not_rewrite_or_validate_input() -> Result<(), &'static str>
{
    let (mut app, key) = draft();
    let Some(form) = &mut app.editor else {
        return Err("Missing draft fixture");
    };
    form.input(Field::Title, "Mine  ".into());
    form.input(Field::Date, "2026-".into());
    let revision = app.draft_revision;
    let mut latest = detail("Old", 1);
    latest.muted = true;
    latest.children = 4;
    deliver(&mut app, Job::RestoreItem(key), latest);
    assert!(app.error.is_none() && app.banner.is_none());
    assert!(app.draft_available && !app.unsaved);
    assert_eq!(app.draft_revision, revision);
    assert!(app.editor.as_ref().is_some_and(|f| {
        f.dirty
            && f.conflict.is_none()
            && f.item.title == "Mine  "
            && f.date == "2026-"
            && f.prior.as_ref().is_some_and(|p| p.muted && p.children == 4)
    }));
    Ok(())
}

#[test]
fn independent_changes_are_merged_once_across_repeated_restores() {
    for component in 0..3 {
        let (mut app, key) = draft();
        let latest = || {
            let mut value = detail("Old", 1);
            match component {
                0 => {
                    value.version = Uuid::from_u128(2);
                    value.item.note = Some("Shared".into());
                }
                1 => value.revision = Some(Uuid::from_u128(3)),
                _ => value.alert_version = Some(Uuid::from_u128(4)),
            }
            value
        };
        deliver(&mut app, Job::RestoreItem(key), latest());
        assert!(app.error.is_some() && app.unsaved);
        assert!(app.editor.as_ref().is_some_and(|f| {
            f.item.title == "Mine" && f.conflict.is_none() && (component != 0 || f.note == "Shared")
        }));
        let revision = app.draft_revision;
        app.error = None;
        app.unsaved = false;
        deliver(&mut app, Job::RestoreItem(key), latest());
        assert!(app.error.is_none() && !app.unsaved);
        assert_eq!(app.draft_revision, revision);
    }
}

#[test]
fn overlapping_edits_and_trash_still_require_review() {
    let mut trashed = detail("Old", 1);
    trashed.reason = Some("Removed".into());
    for latest in [detail("Theirs", 2), trashed] {
        let (mut app, key) = draft();
        deliver(&mut app, Job::RestoreItem(key), latest);
        assert!(app.panel == Panel::Editor && app.error.is_some());
        assert!(
            app.editor
                .as_ref()
                .is_some_and(|f| f.conflict.is_some() && f.item.title == "Mine")
        );
    }
}

#[test]
fn rejected_write_is_visible_even_when_the_base_is_current() {
    let (mut app, key) = draft();
    deliver(&mut app, Job::Reconcile(key), detail("Old", 1));
    assert!(
        app.error
            .as_deref()
            .is_some_and(|s| s.contains("not saved"))
    );
    assert!(!app.unsaved);
}
