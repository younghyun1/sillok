//! Planned time is hollow, actual activity is filled. The rail never guesses peer status.

use crate::{
    access::widgets::button,
    app::{
        events::{Action, Panel, Ui},
        model::App,
        viewport::Rail,
    },
    controls::{
        parts::*,
        styles::{self, Kind},
        time,
    },
    icon,
};
use iced::{
    Center, Fill,
    widget::{Column, column, container, row, rule, space, text},
};
use sillok_core::{
    action::Outcome,
    client::{Page, Pane, Tick},
};

/// Keep long schedules bounded even when the primary list has only one row.
pub fn view(app: &App) -> View<'_> {
    let mut header = row![heading("Timeline", 18), space::horizontal()]
        .spacing(10)
        .align_y(Center);
    if app.panel == Panel::Timeline {
        header = header.push(glyph(icon::x(), "Back", Ui::Back));
    }
    let date = app.query.date.strftime("%a, %-d %b").to_string();
    let mut rail = column![
        header,
        row![
            small(date),
            space::horizontal(),
            glyph(icon::chevron_left(), "Previous day", Ui::Day(-1)),
            glyph(icon::chevron_right(), "Next day", Ui::Day(1))
        ]
        .align_y(Center)
    ]
    .spacing(10);
    if let Some(page) = &app.page {
        // Keep open reminders visible even when a large import lands earlier today.
        let today = app.query.date == app.today() && app.query.pane != Pane::Upcoming;
        let visible = Rail::new(
            &page.timeline,
            app.now,
            today && app.query.pane == Pane::Today,
            app.earlier,
        );
        if visible.foldable != 0 {
            let verb = if app.earlier { "Hide" } else { "Show" };
            let label = format!("{verb} earlier activity ({})", visible.foldable);
            rail = rail.push(labelled(label, Ui::Earlier, Kind::Muted));
        }
        let base = app.rail.min(visible.len().saturating_sub(1) / 32);
        let start = base * 32;
        let mut ticks = Column::new().spacing(7).width(Fill);
        let boundary = visible.boundary;
        let mut previous = None;
        for (index, tick) in visible.visible().enumerate().skip(start).take(32) {
            let date = app.zone.to_datetime(tick.when).date();
            if app.query.pane == Pane::Upcoming && previous != Some(date) {
                ticks = ticks.push(heading(date.strftime("%a, %-d %b").to_string(), 14));
                previous = Some(date);
            }
            if today && index == boundary {
                ticks = ticks.push(marker(app));
            }
            ticks = ticks.push(entry(app, tick));
        }
        if today && boundary == visible.len() && visible.len() <= start + 32 {
            ticks = ticks.push(marker(app));
        }
        if page.timeline.is_empty() {
            ticks = ticks
                .push(space::vertical().height(10))
                .push(small("No times or activity on this page."))
                .push(action(
                    icon::plus(),
                    "Set a reminder",
                    Ui::New(sillok_forms::edit::Creation::Chore),
                    Kind::Muted,
                ));
        }
        if page.condensed {
            ticks = ticks.push(small(
                "Dense schedules are condensed. Narrow the date or archive filter.",
            ));
        }
        if app.query.pane != Pane::Upcoming && (page.condensed || visible.foldable != 0) {
            ticks = ticks.push(labelled("View day history", Ui::Journal(true), Kind::Muted));
        }
        rail = rail.push(scrollable(ticks).id("rail").height(Fill));
        if visible.len() > 32 {
            let mut paging = row![
                small(format!("{} of {}", base + 1, visible.len().div_ceil(32))),
                space::horizontal()
            ]
            .align_y(Center);
            if base > 0 {
                paging = paging.push(glyph(icon::chevron_left(), "Earlier", Ui::Rail(base - 1)));
            }
            if start + 32 < visible.len() {
                paging = paging.push(glyph(icon::chevron_right(), "Later", Ui::Rail(base + 1)));
            }
            rail = rail.push(paging);
        }
        rail = rail.push(rule::horizontal(1)).push(sync(app, page));
    }
    container(rail)
        .padding([24, 16])
        .width(Fill)
        .height(Fill)
        .style(styles::navigation)
        .into()
}

/// Use a distinct text marker without an idle minute-tick redraw loop.
fn marker(app: &App) -> View<'_> {
    row![
        heading("Now", 13).color(app.ink().accent),
        rule::horizontal(1)
    ]
    .align_y(Center)
    .spacing(10)
    .into()
}

/// A scheduled check-in uses its own slot, including when another time is next in the list.
fn entry<'a>(app: &'a App, tick: &'a Tick) -> View<'a> {
    let ink = app.ink();
    let (mark, status) = match tick.planned {
        None if tick.finished.is_some() => (icon::circle_check().color(ink.accent), ""),
        None => (icon::history().color(ink.soft), ""),
        Some(v) if v.slot.paused => (icon::circle_dashed().color(ink.soft), "Paused"),
        Some(v) if v.slot.skipped || v.outcome == Some(Outcome::Skip) => {
            (icon::circle_dashed().color(ink.soft), "Skipped")
        }
        Some(v) if matches!(v.outcome, Some(Outcome::Done { .. })) => {
            (icon::check().color(ink.accent), "Recorded")
        }
        Some(v) if matches!(v.outcome, Some(Outcome::Snooze { .. })) => {
            (icon::clock_3().color(ink.soft), "Snoozed")
        }
        Some(v) if v.slot.adjusted => (icon::circle().color(ink.soft), "Clock change"),
        Some(_) => (icon::circle().color(ink.soft), ""),
    };
    let label = text(tick.label.as_str())
        .size(13)
        .wrapping(text::Wrapping::WordOrGlyph);
    let at = small(time::clock(app, tick.when));
    let link = button(
        row![at, mark.size(14), label.width(Fill)]
            .spacing(8)
            .align_y(Center),
    )
    .style(styles::button(Kind::Quiet))
    .padding([5, 1])
    .width(Fill)
    .on_press(Ui::Open(tick.key));
    let mut block = column![link].spacing(2);
    if let Some(v) = tick.planned {
        if v.open() {
            block = block.push(
                row![
                    contextual(
                        icon::check(),
                        "Done",
                        &tick.label,
                        Ui::Slot(Box::new(v), Action::Done)
                    ),
                    contextual(
                        icon::timer(),
                        "Snooze…",
                        &tick.label,
                        Ui::Slot(Box::new(v), Action::Snooze)
                    ),
                    labelled("Skip", Ui::Slot(Box::new(v), Action::Skip), Kind::Muted)
                        .context(&tick.label)
                ]
                .spacing(2)
                .align_y(Center)
                .padding([0, 24]),
            );
        }
        if !status.is_empty() {
            let subtitle = match (v.outcome, v.actual) {
                (Some(Outcome::Snooze { until }), _) => small(format!(
                    "Snoozed until {}",
                    relative_time(app, tick.when, until)
                )),
                (Some(Outcome::Done { .. } | Outcome::Skip), Some(at)) => {
                    small(format!("{status} at {}", relative_time(app, tick.when, at)))
                }
                _ => small(status),
            };
            let mut actions = row![subtitle].spacing(8).align_y(Center);
            if tick.can_undo {
                actions = actions.push(contextual(
                    icon::undo_2(),
                    "Undo this check-in",
                    &tick.label,
                    Ui::Slot(Box::new(v), Action::Undo),
                ));
            }
            block = block.push(container(actions).padding([0, 28]));
        }
    }
    block.into()
}

/// A snooze or check-in can land on another civil date without changing the nominal slot.
fn relative_time(app: &App, planned: jiff::Timestamp, actual: jiff::Timestamp) -> String {
    let local = app.zone.to_datetime(actual);
    if local.date() == app.zone.to_datetime(planned).date() {
        time::clock(app, actual)
    } else {
        format!(
            "{} · {}",
            local.strftime("%-d %b"),
            time::clock(app, actual)
        )
    }
}

/// Server acceptance never claims delivery to offline devices.
fn sync<'a>(app: &'a App, page: &Page) -> View<'a> {
    let label = if page.conflicts > 0 {
        format!("Review changes ({})", page.conflicts)
    } else if page.destinations == 0 {
        "This device only".into()
    } else if page.pending > 0 {
        format!("{} pending", page.pending)
    } else if page.last_sync.is_some() {
        "Synced to server".into()
    } else {
        "Waiting for sync".into()
    };
    let glyph = if page.destinations == 0 {
        icon::lock_keyhole()
    } else {
        icon::refresh_cw()
    };
    let mut group = column![
        action(
            glyph,
            label,
            Ui::Panel(if page.conflicts > 0 {
                Panel::Review
            } else {
                Panel::Share
            }),
            Kind::Muted
        )
        .width(Fill)
    ]
    .spacing(4);
    if app.muted || !app.issues.is_empty() {
        group = group.push(labelled(
            if app.muted {
                "Reminders muted"
            } else {
                "Review reminders"
            },
            Ui::Panel(Panel::Settings),
            Kind::Active,
        ));
    }
    group.into()
}
