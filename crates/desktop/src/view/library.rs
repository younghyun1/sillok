//! Compact archive drawer and saved views.

use crate::{
    access::widgets::button,
    app::{
        events::{Panel, Ui},
        model::App,
    },
    controls::{
        palette::decoration,
        parts::*,
        styles::{self, Kind},
    },
    icon,
};
use iced::{
    Center, Fill,
    widget::{Column, Text, column, container, row, space, text},
};
use sillok_core::client::{Pane, Ref};
use uuid::Uuid;

/// A stable title for each primary pane.
pub fn title(pane: Pane) -> &'static str {
    match pane {
        Pane::Today => "Today",
        Pane::All => "All tasks",
        Pane::Inbox => "Inbox",
        Pane::Upcoming => "Upcoming",
        Pane::History | Pane::Journal => "History",
        Pane::Trash => "Trash",
        Pane::Insights => "Insights",
        Pane::Search => "Search",
    }
}

/// Resolve labels without duplicating them in the query model.
pub fn current(app: &App) -> &str {
    if let Some(state) = &app.session {
        if let Some(id) = app.query.category
            && let Some((_, _, group)) = state.catalog.groups.iter().find(|(_, _, g)| g.id == id)
        {
            return group.name.as_ref();
        }
        if let Some(key) = app.query.view
            && let Some((_, _, view)) = state
                .catalog
                .views
                .iter()
                .find(|(a, _, v)| *a == key.archive && v.id == key.item)
        {
            return view.name.as_ref();
        }
    }
    // A date keeps the selected item for its timeline, even after leaving Insights.
    if app.query.pane == Pane::Insights && app.query.only.is_some() {
        "Task trend"
    } else if app.query.parent.is_some() {
        "Children"
    } else {
        title(app.query.pane)
    }
}

/// Only visible archive roles can become a creation destination.
pub fn archive(app: &App, id: Uuid) -> &str {
    match app.archive(id) {
        Some(value) => &value.name,
        None => "Unavailable",
    }
}

/// Navigation state is distinct from the archive filter and keyboard focus.
fn entry<'a>(app: &'a App, pane: Pane, glyph: Text<'a>) -> Press<'a> {
    let active = (app.query.pane == pane
        || (app.query.pane == Pane::History && pane == Pane::Journal))
        && !matches!(app.panel, Panel::Settings | Panel::Share)
        && app.query.category.is_none()
        && app.query.view.is_none()
        && app.query.parent.is_none();
    action(
        glyph,
        title(pane),
        Ui::Nav(pane),
        if active { Kind::Active } else { Kind::Quiet },
    )
    .width(Fill)
}

/// A single scroll area can accommodate a large catalog while Settings and Lock stay anchored.
pub fn sidebar(app: &App) -> View<'_> {
    let mut brand = row![logo(app, 38), heading("Sillok", 22), space::horizontal()]
        .align_y(Center)
        .spacing(9);
    if app.panel == Panel::Menu {
        brand = brand.push(glyph(icon::x(), "Close", Ui::Back));
    }
    let mut links = column![
        entry(app, Pane::Today, icon::calendar_days()),
        action(
            icon::bell(),
            "Reminders",
            Ui::Panel(Panel::Reminders),
            if app.panel == Panel::Reminders {
                Kind::Active
            } else {
                Kind::Quiet
            }
        )
        .width(Fill),
        entry(app, Pane::Inbox, icon::inbox()),
        entry(app, Pane::Upcoming, icon::calendar_clock()),
        entry(app, Pane::All, icon::list_checks()),
        entry(app, Pane::Journal, icon::history()),
        entry(app, Pane::Insights, icon::chart_no_axes_column()),
        entry(app, Pane::Trash, icon::trash_2())
    ]
    .spacing(3)
    .width(Fill);
    if let Some(state) = &app.session {
        links = links.push(section("Archives"));
        let all = if app.query.archive.is_none() {
            Kind::Active
        } else {
            Kind::Muted
        };
        links = links.push(action(icon::archive(), "Together", Ui::Scope(None), all).width(Fill));
        for archive in &state.archives {
            let id = archive.scope.archive;
            let mark = if archive.kind == "shared" {
                icon::users()
            } else if state.work == id {
                icon::folder()
            } else {
                icon::house()
            };
            let kind = if app.query.archive == Some(id) {
                Kind::Active
            } else {
                Kind::Quiet
            };
            links = links
                .push(action(mark, archive.name.as_str(), Ui::Scope(Some(id)), kind).width(Fill));
        }
        if !state.catalog.views.is_empty() {
            links = links.push(section("Views"));
            for (archive, _, view) in &state.catalog.views {
                let key = Ref {
                    archive: *archive,
                    item: view.id,
                };
                let kind = if app.query.view == Some(key) {
                    Kind::Active
                } else {
                    Kind::Quiet
                };
                links = links.push(
                    action(icon::list_filter(), view.name.as_ref(), Ui::View(key), kind)
                        .width(Fill),
                );
            }
        }
        if !state.catalog.groups.is_empty() {
            links = links.push(section("Categories"));
            for (archive, _, group) in &state.catalog.groups {
                if app.query.archive.is_some_and(|filter| filter != *archive) {
                    continue;
                }
                let active = app.query.category == Some(group.id);
                let symbol = icon::tag()
                    .size(14)
                    .color_maybe(group.accent.map(decoration));
                let line = row![symbol, text(group.name.as_ref()).size(14)]
                    .spacing(9)
                    .align_y(Center);
                links = links.push(
                    button(line)
                        .style(styles::button(if active {
                            Kind::Active
                        } else {
                            Kind::Quiet
                        }))
                        .width(Fill)
                        .padding([8, if group.parent.is_some() { 22 } else { 11 }])
                        .on_press(Ui::Group(*archive, group.id)),
                );
            }
        }
    }
    links = links.push(
        action(
            icon::plus(),
            "Organize",
            Ui::Panel(Panel::Organize),
            Kind::Muted,
        )
        .width(Fill),
    );
    let footer = Column::new()
        .push(
            action(
                icon::settings(),
                "Settings",
                Ui::Panel(Panel::Settings),
                if matches!(app.panel, Panel::Settings | Panel::Share) {
                    Kind::Active
                } else {
                    Kind::Quiet
                },
            )
            .width(Fill),
        )
        .push(
            action(
                icon::lock_keyhole(),
                "Lock vault",
                Ui::Panel(Panel::ConfirmLock),
                Kind::Muted,
            )
            .width(Fill),
        );
    container(column![brand, scrollable(links).height(Fill), footer].spacing(18))
        .padding([20, 12])
        .height(Fill)
        .width(Fill)
        .style(styles::navigation)
        .into()
}

/// A small navigation section header.
fn section(label: &'static str) -> View<'static> {
    container(small(label))
        .padding(iced::Padding {
            top: 12.,
            right: 8.,
            bottom: 3.,
            left: 10.,
        })
        .into()
}
