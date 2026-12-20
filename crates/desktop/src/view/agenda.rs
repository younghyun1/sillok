//! Virtual task rows, date strip and keyset controls.

use super::{library, rows::list};
use crate::{
    access::widgets::button,
    app::{
        events::{Panel, Ui},
        model::App,
    },
    controls::{
        parts::*,
        styles::{self, Kind},
    },
    icon,
};
use iced::{
    Center, Fill,
    widget::{Column, Row, column, container, row, space, text},
};
use jiff::SignedDuration;
use sillok_core::client::{Page, Pane};
use sillok_forms::edit::Creation;

/// Dates and actions remain fixed as the bounded result window scrolls.
pub fn view(app: &App) -> View<'_> {
    let mut body = Column::new().spacing(12).height(Fill);
    let journal = app.query.pane == Pane::Journal;
    if matches!(app.query.pane, Pane::Journal | Pane::History) {
        body = body.push(super::journal::tabs(app));
    }
    if (app.query.pane == Pane::Today && app.size.height > 520.)
        || (journal && app.size.height > 630. && app.size.width >= 600.)
    {
        body = body.push(week(app));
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
        body = body.push(empty(app));
    } else {
        body = body.push(summary(app, page)).push(list(app, page));
    }
    if app.query.pane == Pane::Today
        && app.bulk.is_empty()
        && let Some(disclosure) = super::finished::link(app, page)
    {
        body = body.push(disclosure);
    }
    if page.next.is_some() || app.query.after.is_some() {
        let mut pager = Row::new().align_y(Center).spacing(10);
        if app.query.after.is_some() {
            pager = pager.push(action(
                icon::chevron_left(),
                "Previous",
                Ui::Previous,
                Kind::Muted,
            ));
        }
        pager = pager.push(space::horizontal());
        if page.next.is_some() {
            pager = pager.push(action(
                icon::chevron_right(),
                if journal { "Earlier" } else { "More" },
                Ui::Next,
                Kind::Muted,
            ));
        }
        body = body.push(pager);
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

/// Anchor on the configured week start without assuming a 24-hour day in a time zone.
fn week(app: &App) -> View<'_> {
    let selected = app.query.date;
    let offset = i64::from(selected.weekday().to_monday_zero_offset());
    let offset = if app.preferences.sunday {
        (offset + 1) % 7
    } else {
        offset
    };
    let single = app.size.width < 430.;
    let (previous, next, delta) = if single {
        ("Previous day", "Next day", 1)
    } else {
        ("Previous week", "Next week", 7)
    };
    let mut strip = row![glyph(icon::chevron_left(), previous, Ui::Day(-delta))]
        .align_y(Center)
        .spacing(4);
    if single {
        strip = strip.push(
            labelled(
                selected.strftime("%a, %-d %b").to_string(),
                Ui::Today,
                Kind::Active,
            )
            .width(Fill),
        );
    } else {
        for i in 0..7 {
            if let Ok(date) = selected.checked_add(SignedDuration::from_hours(24 * (i - offset))) {
                let active = date == selected;
                let kind = if active {
                    Kind::Primary
                } else if date == app.today() {
                    Kind::Active
                } else {
                    Kind::Quiet
                };
                let label = column![
                    text(date.strftime("%a").to_string()).size(12),
                    heading(date.day().to_string(), 16)
                ]
                .align_x(Center)
                .spacing(3);
                strip = strip.push(
                    button(container(label).center_x(Fill))
                        .padding([8, 1])
                        .width(Fill)
                        .style(styles::button(kind))
                        .toggle(active)
                        .on_press(Ui::Date(date)),
                );
            }
        }
    }
    strip
        .push(glyph(icon::chevron_right(), next, Ui::Day(delta)))
        .into()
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
    let suffix = if app.query.after.is_some() || page.next.is_some() {
        " on this page"
    } else {
        ""
    };
    let label = if app.query.pane == Pane::Today {
        format!("{n} open{suffix}")
    } else {
        let count = page.items.len();
        let noun = if count == 1 { "item" } else { "items" };
        format!("{count} {noun}{suffix}")
    };
    let mut controls = row![heading(label, 14), space::horizontal()]
        .align_y(Center)
        .spacing(6);
    if app.query.date != app.today() {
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
fn empty(app: &App) -> View<'_> {
    let filtered = app.query.view.is_some()
        || app.query.category.is_some()
        || app.query.parent.is_some()
        || app.search.is_some();
    let (title, detail) = if filtered {
        ("No matches", "Try a different search or clear the filter.")
    } else {
        match app.query.pane {
            Pane::History => (
                "No activity yet",
                "Recorded work and past changes will appear here.",
            ),
            Pane::Trash => ("Trash is empty", "Removed tasks can be restored here."),
            Pane::Upcoming => (
                "Nothing scheduled",
                "Add a due date or a repeating chore to plan ahead.",
            ),
            Pane::Inbox => (
                "Inbox is clear",
                "Tasks without dates or schedules appear here.",
            ),
            _ => ("A clear day", "Add a task or set up a repeating reminder."),
        }
    };
    let mut empty = column![logo(app, 72), heading(title, 21), small(detail)]
        .align_x(Center)
        .spacing(12);
    if filtered {
        empty = empty.push(labelled("Clear filter", Ui::Clear, Kind::Outline));
    } else if app.query.pane != Pane::Trash {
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
    if app.query.archive.is_some() {
        empty = empty.push(labelled("Show all archives", Ui::Scope(None), Kind::Muted));
    }
    container(scrollable(empty)).center(Fill).into()
}
