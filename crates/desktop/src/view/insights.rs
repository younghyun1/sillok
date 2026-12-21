//! Planned-day heatmaps and exact text totals share the same bounded projection.

use super::{
    chores,
    heatmap::{Grid, shade},
};
use crate::{
    app::{events::Ui, model::App},
    controls::{parts::*, styles::Kind},
    icon,
};
use iced::{
    Center, Fill,
    widget::{Column, Row, column, container, row, rule, text},
};
use sillok_core::{
    analytics::{Cell, Summary},
    client::Report,
};

/// Display a denominator only after all pages arrive.
pub fn view(app: &App, width: f32) -> View<'_> {
    let mut ranges = Row::new().spacing(6);
    for (days, label) in [
        (7, "Week"),
        (28, "4 weeks"),
        (91, "13 weeks"),
        (365, "Year"),
    ] {
        ranges = ranges.push(choice(label, app.days == days, Ui::InsightDays(days)));
    }
    let dates = row![
        glyph(
            icon::chevron_left(),
            "Previous range",
            Ui::Day(-(app.days as i16))
        ),
        labelled(
            format!("Through {}", app.query.date.strftime("%b %-d, %Y")),
            super::dates::agenda(),
            Kind::Muted
        ),
        glyph(
            icon::chevron_right(),
            "Next range",
            Ui::Day(app.days as i16)
        ),
    ]
    .align_y(Center)
    .spacing(2);
    let mut body = column![
        row![ranges.wrap().vertical_spacing(5), dates]
            .align_y(Center)
            .spacing(12)
            .wrap()
            .vertical_spacing(4)
    ]
    .spacing(14);
    let report = match &app.report {
        Some(value) if !app.loading && value.next.is_none() => value,
        _ => return body.push(small("Summarizing local history…")).into(),
    };
    if report.incomplete {
        body = body.push(
            small("Partial range. Choose a shorter period or a more specific view.")
                .color(app.ink().warning),
        );
    }
    let selected = app
        .query
        .only
        .and_then(|key| report.chores.rows.iter().find(|chore| chore.key == key));
    if let Some(key) = app.query.only {
        body = body.push(action(
            icon::chevron_left(),
            "All check-ins",
            Ui::Chore(None),
            Kind::Quiet,
        ));
        if let Some(chore) = selected {
            body = body.push(chores::focused(app, chore));
            if !app.table {
                body = body.push(calendar(app, report, selected, width));
            }
        } else {
            body = body.push(labelled("Task details", Ui::Open(key), Kind::Outline));
        }
    } else if !app.table {
        body = body.push(chores::overview(app, report));
    }
    let mut total = Summary::default();
    let mut activity = 0u64;
    for day in &report.days {
        total += day.counts;
        activity = activity.saturating_add(day.work);
    }
    let percent = match total.percent() {
        Some(value) => format!("{value}% of due reminders completed"),
        None => "Nothing due yet".into(),
    };
    body = body.push(heading(percent, 19)).push(small(format!(
        "{} done · {} unlogged · {} skipped · {} paused · {} upcoming",
        total.done, total.missed, total.skipped, total.paused, total.upcoming
    )));
    if selected.is_some() {
        body = body.push(small(format!(
            "Counts each scheduled time in {}. Unlogged times include today. Gaps count whole days.",
            app.query.zone
        )));
    } else {
        body = body.push(small(format!(
            "{activity} work events · planned days in {}",
            app.query.zone
        )));
    }
    if total.done > 0 {
        body = body.push(small(format!(
            "{} late · mean offset {:+.1} min",
            total.late,
            total.latency_ms as f64 / 60_000. / total.done as f64
        )));
    }
    for quantity in &report.amounts {
        let value = quantity.amount as f64 / 10f64.powi(i32::from(quantity.scale));
        body = body.push(heading(
            format!(
                "{value:.precision$} {}",
                quantity.unit,
                precision = usize::from(quantity.scale)
            ),
            15,
        ));
    }
    let mut tools = row![labelled(
        if app.table {
            "Show charts"
        } else {
            "Show data table"
        },
        Ui::Table,
        Kind::Outline
    )]
    .spacing(8);
    if !report.incomplete {
        tools = tools.push(labelled("Copy CSV", Ui::Export, Kind::Muted));
    }
    body = body
        .push(tools.wrap().vertical_spacing(4))
        .push(rule::horizontal(1));
    if app.table {
        body = body.push(table(report, selected));
    } else {
        if selected.is_none() {
            body = body.push(calendar(app, report, None, width));
        }
        body = body
            .push(heading("By weekday and hour", 16))
            .push(hours(app, report))
            .push(small(
                "Midnight to 23:00 in the viewing time zone. An outline marks unlogged times.",
            ));
    }
    body = body.push(small(
        "The percentage excludes skipped, paused and upcoming reminders.",
    ));
    scrollable(container(body).width(Fill).padding([0, 5]))
        .height(Fill)
        .id("insights")
        .into()
}

/// Show the selected calendar above timing statistics so a missed day is one click away.
fn calendar<'a>(
    app: &App,
    report: &'a Report,
    selected: Option<&'a sillok_core::chores::Chore>,
    width: f32,
) -> View<'a> {
    let grid = Grid {
        rows: &report.days,
        marks: selected.map(|c| c.marks.as_slice()),
        sunday: app.preferences.sunday,
        today: app.today(),
    };
    // Subtract the scroll content's inline padding before selecting the column count.
    let chart = super::calendar::view(grid, app.months, width - 10.);
    let title = if selected.is_some() {
        "Chore calendar"
    } else {
        "All planned days"
    };
    let mut head = row![heading(title, 16)].align_y(Center).spacing(12);
    if !grid.short() {
        head = head.push(labelled(
            if app.months { "Heatmap" } else { "Months" },
            Ui::Months,
            Kind::Outline,
        ));
    }
    let range = match (report.days.first(), report.days.last()) {
        (Some(first), Some(last)) => format!(
            "{} to {}",
            first.date.strftime("%b %-d, %Y"),
            last.date.strftime("%b %-d, %Y")
        ),
        _ => String::new(),
    };
    column![]
        .spacing(8)
        .push(head.wrap().vertical_spacing(5))
        .push(small(range))
        .push(chart)
        .push(chores::legend())
        .push(small(
            "Choose a day to open its timeline. The outline marks today.",
        ))
        .into()
}

/// Navigable rows expose exact values independently of the color scale.
fn table<'a>(report: &'a Report, selected: Option<&'a sillok_core::chores::Chore>) -> View<'a> {
    let mut rows = Column::new().spacing(5);
    for (i, day) in report.days.iter().enumerate().rev() {
        let s = day.counts;
        let date = match selected.and_then(|c| c.marks.get(i)) {
            Some(mark) => format!("{} · {}", day.date, mark.label()),
            None => day.date.to_string(),
        };
        rows=rows.push(labelled(date,Ui::Date(day.date),Kind::Active))
            .push(small(format!("{} done · {} unlogged · {} skipped · {} paused · {} upcoming · {} late · {} work events",
                s.done,s.missed,s.skipped,s.paused,s.upcoming,s.late,day.work)));
    }
    rows = rows.push(heading("Weekdays and hours with activity", 16));
    for (idx, counts) in report
        .hours
        .iter()
        .enumerate()
        .filter(|(_, s)| s.cell() != Cell::Empty)
    {
        let name = day_name(idx / 24);
        rows = rows.push(small(format!(
            "{name} {:02}:00 · {} done · {} unlogged · {} skipped · {} paused · {} upcoming",
            idx % 24,
            counts.done,
            counts.missed,
            counts.skipped,
            counts.paused,
            counts.upcoming
        )));
    }
    rows.into()
}

/// Weekday columns follow the profile's locale preference.
fn day_name(i: usize) -> &'static str {
    ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][i % 7]
}

/// Seven rows of twenty-four bins. Empty bins are distinct from zero-percent misses.
fn hours<'a>(app: &App, report: &'a Report) -> View<'a> {
    let mut matrix = Column::new().spacing(4);
    let ink = app.ink();
    for i in 0..7 {
        let day = if app.preferences.sunday {
            (i + 6) % 7
        } else {
            i
        };
        let mut bins = row![small(day_name(day)).width(34)]
            .spacing(2)
            .align_y(Center);
        for counts in report.hours.iter().skip(day * 24).take(24) {
            let color = shade(ink, *counts);
            let border = if counts.missed > 0 {
                ink.warning
            } else {
                color
            };
            bins = bins.push(
                container(text(""))
                    .width(Fill)
                    .height(15)
                    .style(move |_| crate::controls::styles::panel(color, border, 3.)),
            );
        }
        matrix = matrix.push(bins);
    }
    matrix.into()
}
