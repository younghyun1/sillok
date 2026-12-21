//! Virtual task rows, date strip and keyset controls.

use super::{library, rows::list};
use crate::{
    app::{
        events::{Panel, Ui},
        model::App,
    },
    controls::{parts::*, styles::Kind},
    icon,
};
use iced::{
    Center, Fill,
    widget::{Column, column, container, row, space},
};
use sillok_core::client::{Page, Pane};
use sillok_forms::edit::Creation;

/// Dates and actions remain fixed as the bounded result window scrolls.
pub fn view(app: &App) -> View<'_> {
    let mut body = Column::new().spacing(12).height(Fill);
    let journal = app.query.pane == Pane::Journal;
    if let Some(key) = app.query.only
        && app.query.pane == Pane::Today
    {
        body = body.push(
            row![
                action(
                    icon::chevron_left(),
                    "Check-ins",
                    Ui::Chore(Some(key)),
                    Kind::Quiet
                ),
                labelled("Show all tasks", Ui::Clear, Kind::Outline),
            ]
            .spacing(6)
            .wrap()
            .vertical_spacing(4),
        );
    }
    if matches!(app.query.pane, Pane::Journal | Pane::History) {
        body = body.push(super::journal::tabs(app));
    }
    if (matches!(app.query.pane, Pane::Today | Pane::Upcoming) && app.size.height > 540.)
        || (journal && app.size.height > 630. && app.size.width >= 600.)
    {
        body = body.push(super::dates::week(app));
    }
    if app.search.is_some() && app.query.text.starts_with('>') {
        return commands(app);
    }
    let Some(page) = &app.page else {
        return body
            .push(small(if app.loading {
                "Reading your vault…"
            } else {
                "No page available."
            }))
            .into();
    };
    if journal {
        body = body.push(super::journal::view(app, page));
    } else if page.items.is_empty() {
        if app.query.supports_outline() && app.search.is_none() {
            body = body.push(summary(app, page));
        }
        body = body.push(empty(app, page));
    } else {
        body = body.push(summary(app, page)).push(list(app, page));
    }
    if app.query.pane == Pane::Today
        && app.bulk.is_empty()
        && let Some(disclosure) = super::finished::link(app, page)
    {
        body = body.push(disclosure);
    }
    if super::pager::visible(app, page) {
        body = body.push(super::pager::list(app, page));
    }
    if !page.items.is_empty() && app.query.pane != Pane::Trash && app.size.height > 480. {
        let add = action(
            icon::plus(),
            "Add a task…",
            Ui::New(Creation::Task),
            Kind::Muted,
        )
        .width(Fill);
        body = body.push(
            row![add, small(library::archive(app, app.target()))]
                .spacing(6)
                .align_y(Center),
        );
    }
    body.into()
}

/// A command entered after a greater-than sign never changes or runs task content.
fn commands(app: &App) -> View<'_> {
    let mut results = column![small("Commands")].spacing(4);
    let mut found = false;
    for (name, intent) in crate::app::search::commands(&app.query.text) {
        let kind = if found { Kind::Quiet } else { Kind::Active };
        results = results.push(action(icon::command(), name, intent, kind).width(Fill));
        found = true;
    }
    if !found {
        results = results.push(small("No matching commands. Press Escape to return."));
    }
    scrollable(results).height(Fill).into()
}

/// Count eligible rows on this page, never every future repetition.
fn summary<'a>(app: &'a App, page: &'a Page) -> View<'a> {
    if !app.bulk.is_empty() {
        return row![
            heading(format!("{} selected", app.bulk.len()), 14),
            space::horizontal(),
            labelled("Edit selection", Ui::Panel(Panel::Bulk), Kind::Active),
            glyph(icon::x(), "Clear selection", Ui::Back)
        ]
        .align_y(Center)
        .into();
    }
    let n = page
        .items
        .iter()
        .filter(|r| !r.completed && !r.trashed && (!r.scheduled || r.next.is_some()))
        .count();
    let suffix = if app.query.after.is_some() || app.query.number.is_some() || page.next.is_some() {
        " on this page"
    } else {
        ""
    };
    let label = if app.query.outline.is_some() {
        super::outline::summary(app, page)
    } else if app.query.pane == Pane::Today {
        format!("{n} open{suffix}")
    } else if let Some(position) = page.pagination.filter(|p| p.pages > 1) {
        let offset = position
            .number
            .saturating_sub(1)
            .saturating_mul(u32::from(app.query.limit));
        let first = offset.saturating_add(1).min(position.total);
        let last = offset
            .saturating_add(page.items.len() as u32)
            .min(position.total);
        format!("{first}–{last} of {} items", position.total)
    } else {
        let count = page.items.len();
        let noun = if count == 1 { "item" } else { "items" };
        format!("{count} {noun}{suffix}")
    };
    let mut controls = row![heading(label, 14), space::horizontal()]
        .align_y(Center)
        .spacing(6);
    if app.query.supports_outline() && app.search.is_none() {
        controls = controls.push(super::outline::layout(app, page));
    }
    if app.size.height <= 540. && matches!(app.query.pane, Pane::Today | Pane::Upcoming) {
        controls = controls.push(glyph(
            icon::calendar_days(),
            "Go to date",
            super::dates::agenda(),
        ));
    }
    if app.query.date != app.today() && app.size.height <= 540. {
        controls = controls.push(labelled("Today", Ui::Today, Kind::Active));
    }
    if app.search.is_some() {
        controls = controls.push(small("Type > for commands"));
    }
    if app.size.width >= 820. {
        controls = controls.push(glyph(
            icon::list_filter(),
            "Filter this view  Ctrl / ⌘ F",
            Ui::ToggleSearch(false),
        ));
    }
    controls.into()
}

/// No seeded data. Present real capture and filter recovery actions.
fn empty<'a>(app: &'a App, page: &'a Page) -> View<'a> {
    let filtered = app.query.view.is_some()
        || app.query.category.is_some()
        || app.query.parent.is_some()
        || app.search.is_some();
    let (title, detail, create) = match &page.empty {
        Some(hint) => (
            hint.title.as_str(),
            hint.detail.as_str(),
            hint.offer_creation,
        ),
        None => ("No items", "Choose another day or archive.", false),
    };
    let mut empty = column![logo(app, 72), heading(title, 21), small(detail)]
        .align_x(Center)
        .spacing(12);
    if filtered {
        empty = empty.push(labelled("Clear filter", Ui::Clear, Kind::Outline));
    } else if create {
        empty = empty.push(
            row![
                action(
                    icon::plus(),
                    "Add task",
                    Ui::New(Creation::Task),
                    Kind::Primary
                ),
                action(
                    icon::repeat_2(),
                    "New chore",
                    Ui::New(Creation::Chore),
                    Kind::Outline
                )
            ]
            .spacing(8)
            .wrap(),
        );
    }
    if !filtered && matches!(app.query.pane, Pane::Today | Pane::All) {
        empty = empty.push(labelled(
            "Browse all items including completed",
            Ui::Journal(false),
            Kind::Outline,
        ));
    }
    if app.query.archive.is_some() {
        empty = empty.push(labelled("Show all archives", Ui::Scope(None), Kind::Muted));
    }
    container(scrollable(empty)).center(Fill).into()
}
