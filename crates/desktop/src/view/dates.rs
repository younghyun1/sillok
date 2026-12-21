//! Civil weeks and a compact month chooser share one column order at every window width.
use crate::{
    access::widgets::button,
    app::{
        dates::{Calendar, Pick, Target, leading, step},
        events::Ui,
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
    widget::{Row, column, container, row, space, text},
};
use jiff::civil::Date;
use sillok_forms::schedule::RuleField;

pub(super) fn agenda() -> Ui {
    show(Target::Agenda)
}

fn show(target: Target) -> Ui {
    Ui::Calendar(Pick::Show(target))
}

/// Preserve manual ISO entry alongside the chooser, including explicitly empty optional fields.
pub fn field_for<'a>(target: Target, value: &'a str) -> View<'a> {
    let key = target.label();
    let control = named(key, "YYYY-MM-DD", value, move |v| target.input(v));
    column![
        small(key),
        row![
            control,
            glyph(icon::calendar_days(), "Choose date", show(target))
        ]
        .spacing(4)
        .align_y(Center)
    ]
    .width(Fill)
    .spacing(5)
    .into()
}

fn weekday(day: usize, sunday: bool) -> &'static str {
    ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][(day + 7 - usize::from(sunday)) % 7]
}

fn range_title(first: Date, last: Date) -> String {
    if first.year() != last.year() {
        format!("{} / {}", first.strftime("%b %Y"), last.strftime("%b %Y"))
    } else if first.month() != last.month() {
        format!("{} / {}", first.strftime("%b"), last.strftime("%b %Y"))
    } else {
        first.strftime("%B %Y").to_string()
    }
}

/// Put navigation above the seven equal-width buttons so small windows still show a full week.
pub fn week(app: &App) -> View<'_> {
    let selected = app.query.date;
    let sunday = app.preferences.sunday;
    let offset = leading(selected, sunday);
    let first = match step(selected, -offset) {
        Some(day) => day,
        None => selected,
    };
    let last = match step(selected, 6 - offset) {
        Some(day) => day,
        None => selected,
    };
    let mut header = row![
        action(
            icon::calendar_days(),
            range_title(first, last),
            show(Target::Agenda),
            Kind::Quiet
        ),
        space::horizontal()
    ]
    .spacing(4)
    .align_y(Center);
    if selected != app.today() {
        header = header.push(labelled("Today", Ui::Date(app.today()), Kind::Active));
    }
    header = header
        .push(glyph(icon::chevron_left(), "Previous week", Ui::Day(-7)))
        .push(glyph(icon::chevron_right(), "Next week", Ui::Day(7)));
    let mut days = Row::new().width(Fill).spacing(4);
    for i in 0..7 {
        let date = match step(selected, i as i64 - offset) {
            Some(v) => v,
            None => {
                days = days.push(space::horizontal());
                continue;
            }
        };
        let active = date == selected;
        let kind = if active {
            Kind::Primary
        } else if date == app.today() {
            Kind::Active
        } else {
            Kind::Quiet
        };
        let label = column![
            text(weekday(i, sunday)).size(12),
            heading(date.day().to_string(), 16)
        ]
        .spacing(2)
        .align_x(Center);
        days = days.push(
            button(container(label).center_x(Fill))
                .padding([6, 0])
                .width(Fill)
                .toggle(active)
                .style(styles::button(kind))
                .on_press(Ui::Date(date)),
        );
    }
    column![header, days].spacing(5).into()
}

/// Exactly six rows keep the month controls in place during repeated next / previous clicks.
pub fn month(app: &App, picker: Calendar) -> View<'_> {
    let start = picker.focus.first_of_month();
    let sunday = app.preferences.sunday;
    let offset = leading(start, sunday);
    let shift = |months| Ui::Calendar(Pick::Shift(months));
    let mut body = column![
        row![
            heading(
                if picker.target == Target::Agenda
                    && app.query.pane == sillok_core::client::Pane::Insights
                {
                    "Through"
                } else {
                    picker.target.label()
                },
                18
            )
            .width(Fill),
            glyph(icon::x(), "Close calendar", Ui::Back)
        ]
        .align_y(Center),
        row![
            glyph(icon::chevron_left(), "Previous month", shift(-1)),
            container(heading(start.strftime("%B %Y").to_string(), 16)).center_x(Fill),
            glyph(icon::chevron_right(), "Next month", shift(1)),
        ]
        .spacing(5)
        .align_y(Center)
    ]
    .spacing(8);
    let mut names = Row::new().spacing(3);
    for i in 0..7 {
        names = names.push(
            small(weekday(i, sunday))
                .size(12)
                .width(Fill)
                .align_x(Center),
        );
    }
    body = body.push(names);
    for week in 0..6 {
        let mut line = Row::new().spacing(3);
        for i in 0..7 {
            let day = match step(start, week * 7 + i - offset) {
                Some(v) => v,
                None => {
                    line = line.push(space::horizontal());
                    continue;
                }
            };
            let focused = picker.focus == day;
            let selected = Some(day) == picker.selected;
            let kind = if focused {
                Kind::Primary
            } else if selected || day == app.today() {
                Kind::Active
            } else if day.month() != start.month() {
                Kind::Muted
            } else {
                Kind::Quiet
            };
            line = line.push(
                button(container(text(day.day().to_string()).size(14)).center_x(Fill))
                    .padding([8, 0])
                    .width(Fill)
                    .toggle(selected)
                    .style(styles::button(kind))
                    .on_press(Ui::Calendar(Pick::Day(day))),
            );
        }
        body = body.push(line);
    }
    let mut footer = row![
        labelled("Today", Ui::Calendar(Pick::Day(app.today())), Kind::Active),
        space::horizontal()
    ]
    .align_y(Center);
    if !matches!(
        picker.target,
        Target::Agenda | Target::Rule(RuleField::Start)
    ) {
        footer = footer.push(labelled(
            "Clear date",
            Ui::Calendar(Pick::Clear),
            Kind::Muted,
        ));
    }
    let summary = picker.focus.strftime("%a, %b %-d, %Y").to_string();
    body = body.push(footer).push(small(summary));
    container(body)
        .padding(15)
        .width(Fill)
        .style(styles::surface)
        .into()
}
