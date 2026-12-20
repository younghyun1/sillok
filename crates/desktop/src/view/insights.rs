//! Planned-day heatmaps and exact text totals share the same bounded projection.

use super::heatmap::{Grid, shade};
use crate::{
    app::{events::Ui, model::App},
    controls::{parts::*, styles::Kind},
    icon,
};
use iced::{
    Center, Fill,
    widget::{Column, Row, canvas, column, container, row, rule, scrollable, text},
};
use sillok_core::{
    analytics::{Cell, Summary},
    client::Report,
};

/// Display a denominator only after all pages arrive.
pub fn view(app: &App) -> View<'_> {
    let mut ranges = Row::new().spacing(6);
    for (days, label) in [
        (7, "Week"),
        (28, "4 weeks"),
        (91, "13 weeks"),
        (365, "Year"),
    ] {
        ranges = ranges.push(choice(label, app.days == days, Ui::InsightDays(days)));
    }
    let mut body = column![
        ranges.wrap().vertical_spacing(5),
        row![
            glyph(
                icon::chevron_left(),
                "Previous range",
                Ui::Day(-(app.days as i16))
            ),
            small(format!("Through {}", app.query.date)),
            glyph(
                icon::chevron_right(),
                "Next range",
                Ui::Day(app.days as i16)
            )
        ]
        .align_y(Center)
        .spacing(6)
    ]
    .spacing(16);
    if let Some(key) = app.query.only {
        let label = match app
            .editor
            .as_ref()
            .filter(|f| f.key == key)
            .and_then(|f| f.prior.as_ref())
        {
            Some(value) => value.item.title.as_str(),
            None => "One task",
        };
        body = body.push(
            row![
                small(label),
                labelled("Entire archive", Ui::Clear, Kind::Outline)
            ]
            .spacing(10)
            .align_y(Center),
        );
    }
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
    let mut total = Summary::default();
    let mut activity = 0u64;
    for day in &report.days {
        total += day.counts;
        activity = activity.saturating_add(day.work);
    }
    let percent = match total.percent() {
        Some(value) => format!("{value}%"),
        None => "No due opportunities".into(),
    };
    body = body
        .push(heading(percent, 28))
        .push(small(format!(
            "{} done · {} missed · {} skipped · {} paused · {} upcoming",
            total.done, total.missed, total.skipped, total.paused, total.upcoming
        )))
        .push(small(format!(
            "{activity} Work events · planned days in {}",
            app.query.zone
        )));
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
        body = body.push(table(report));
    } else {
        let grid = Grid {
            rows: &report.days,
            sunday: app.preferences.sunday,
        };
        let height = if app.days <= 28 { 204 } else { 152 };
        body=body.push(heading("Planned days",16)).push(small(if grid.sunday{"Sunday to Saturday"}else{"Monday to Sunday"}))
            .push(canvas(grid).width(Fill).height(height))
            .push(small("Select a day to inspect its timeline. Darker fills indicate a higher share completed. A line marks a skip or pause."))
            .push(heading("By weekday and hour",16)).push(hours(app,report))
            .push(small("From midnight to 23:00 in the viewing time zone. Misses are marked with an outline."));
    }
    body=body.push(small("Skipped, paused and upcoming opportunities are excluded from the percentage. Work activity counts events, not hours."));
    scrollable(container(body).width(Fill).padding([0, 5]))
        .height(Fill)
        .into()
}

/// Navigable rows expose exact values independently of the color scale.
fn table(report: &Report) -> View<'_> {
    let mut rows = Column::new().spacing(5);
    for day in &report.days {
        let s = day.counts;
        rows=rows.push(labelled(day.date.to_string(),Ui::Date(day.date),Kind::Active))
            .push(small(format!("{} done · {} missed · {} skipped · {} paused · {} upcoming · {} late · {} work events",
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
            "{name} {:02}:00 · {} done · {} missed · {} skipped · {} paused · {} upcoming",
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
