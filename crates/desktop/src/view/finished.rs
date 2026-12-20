//! Completed work provides a second way to find a just-closed item after the Undo window ends.

use crate::{
    app::{
        events::{Panel, Ui},
        model::App,
    },
    controls::{parts::*, styles::Kind, time},
    icon,
};
use iced::{
    Center, Fill,
    widget::{column, row, space},
};
use sillok_core::client::Page;

/// A short count opens details on narrow and wide windows without growing the active task list.
pub(super) fn link<'a>(app: &App, page: &Page) -> Option<View<'a>> {
    let count = page
        .timeline
        .iter()
        .filter(|tick| tick.finished.is_some())
        .count();
    if count == 0 {
        return None;
    }
    let name = if app.query.date == app.today() {
        "Done today"
    } else {
        "Done on this day"
    };
    let suffix = if page.condensed { "+" } else { "" };
    Some(
        action(
            icon::chevron_right(),
            format!("{name} · {count}{suffix}"),
            Ui::Panel(Panel::Finished),
            Kind::Muted,
        )
        .into(),
    )
}

/// Use actual timestamps and the current archive filter. A recurring task can have several check-ins.
pub(super) fn view(app: &App) -> View<'_> {
    let title = app.query.date.strftime("Done · %a, %-d %b").to_string();
    let mut body = column![
        row![
            glyph(icon::chevron_left(), "Back", Ui::Back),
            heading(title, 21),
            space::horizontal()
        ]
        .align_y(Center)
        .spacing(10),
        small("Completed tasks and check-ins, newest first. Select one to review it.")
    ]
    .spacing(12);
    let mut found = false;
    if let Some(page) = &app.page {
        for tick in page
            .timeline
            .iter()
            .rev()
            .filter(|tick| tick.finished.is_some())
        {
            found = true;
            let at = time::clock(app, tick.when);
            let label = format!("{at}    {}", tick.label);
            body = body.push(
                action(icon::circle_check(), label, Ui::Open(tick.key), Kind::Quiet).width(Fill),
            );
        }
        if page.condensed {
            body = body.push(small("Showing recent activity.")).push(labelled(
                "View day history",
                Ui::Journal(true),
                Kind::Outline,
            ));
        }
    }
    if !found {
        body = body.push(small("No completed work in this view."));
    }
    body.into()
}
