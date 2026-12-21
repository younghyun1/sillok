//! A day can include many changes to the same task. Each entry opens the latest inspector.

use super::library;
use crate::{
    access::widgets::button,
    app::{events::Ui, model::App},
    controls::{
        parts::*,
        styles::{self, Kind},
        time,
    },
    icon,
};
use iced::{
    Center, Fill,
    widget::{Column, column, row, space, text},
};
use sillok_core::client::{Page, Pane};

/// Keep the selected day and archive while changing history modes.
pub(super) fn tabs(app: &App) -> View<'_> {
    let daily = app.query.pane == Pane::Journal;
    let mut bar = row![
        choice("By day", daily, Ui::Journal(true)),
        choice("All items", !daily, Ui::Journal(false)),
    ]
    .align_y(Center)
    .spacing(6);
    if !daily || (app.size.height > 630. && app.size.width >= 600.) {
        return bar.wrap().vertical_spacing(4).into();
    }
    let date = app.query.date.strftime("%a, %-d %b %Y").to_string();
    bar = bar
        .push(space::horizontal())
        .push(glyph(icon::chevron_left(), "Previous day", Ui::Day(-1)))
        .push(labelled(date, super::dates::agenda(), Kind::Muted))
        .push(glyph(icon::chevron_right(), "Next day", Ui::Day(1)));
    bar.wrap().vertical_spacing(5).into()
}

/// This page is independently bounded. A wrapped title can use its intrinsic height.
pub(super) fn view<'a>(app: &'a App, page: &'a Page) -> View<'a> {
    let mut items = Column::new().width(Fill).spacing(4);
    for tick in &page.timeline {
        let Some(change) = tick.activity else {
            continue;
        };
        let me = app
            .session
            .as_ref()
            .is_some_and(|s| s.account == change.author);
        let author = if me { "You" } else { "Member" };
        let scope = library::archive(app, tick.key.archive);
        let at = time::clock(app, tick.when);
        let mut context = row![small(scope), small(author)]
            .align_y(Center)
            .spacing(14);
        if change.conflict {
            context = context.push(small("Conflicting edit").color(app.ink().warning));
        }
        let content = column![
            text(tick.label.as_str()).size(15),
            context.wrap().vertical_spacing(4)
        ]
        .spacing(4)
        .width(Fill);
        let line = row![
            heading(at, 14).color(app.ink().accent),
            content,
            icon::chevron_right().size(15)
        ]
        .align_y(Center)
        .spacing(14);
        items = items.push(
            button(line)
                .width(Fill)
                .padding([10, 12])
                .style(styles::button(Kind::Quiet))
                .on_press(Ui::Open(tick.key)),
        );
    }
    if page.timeline.is_empty() {
        items = items
            .push(heading("No activity on this day", 18))
            .push(small("Choose another date or switch to All items."));
    } else {
        items = items.push(small(
            "Showing current titles. Open an item to review its changes.",
        ));
    }
    scrollable(items).id("items").height(Fill).into()
}
