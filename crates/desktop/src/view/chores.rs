//! One target per chore, with a compact, non-interactive history inside it.
use super::{heatmap, library};
use crate::{
    access::widgets::button,
    app::{events::Ui, model::App, paging::CHORES},
    controls::{
        palette::colors,
        parts::*,
        styles::{self, Kind},
    },
    icon,
};
use iced::{
    Center, Fill, Rectangle, Renderer, Theme, mouse,
    widget::{Row, canvas, column, container, row, space, text},
};
use sillok_core::{
    chores::{Chore, Mark},
    client::Report,
};
use sillok_forms::edit::Creation;

/// Keep the row's history in one canvas, so an annual report never creates thousands of widgets.
struct Strip<'a>(&'a [Mark]);

impl canvas::Program<Ui> for Strip<'_> {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let pitch = bounds.width / self.0.len().max(1) as f32;
        let ink = colors(theme);
        for (i, mark) in self.0.iter().enumerate() {
            let cell = Rectangle {
                x: pitch * i as f32,
                y: 0.,
                width: pitch,
                height: bounds.height,
            };
            heatmap::paint(&mut frame, ink, cell, *mark, None);
        }
        vec![frame.into_geometry()]
    }
}

/// Count days here. The calendar's separate totals count individual scheduled times.
fn caption(chore: &Chore) -> String {
    let days = if chore.checked == 1 { "day" } else { "days" };
    let gaps = if chore.gaps == 1 { "gap" } else { "gaps" };
    format!(
        "{} {days} checked in  ·  {} {gaps}",
        chore.checked, chore.gaps
    )
}

/// A single-chore report makes the next useful actions reachable without searching.
pub fn focused<'a>(app: &'a App, chore: &'a Chore) -> View<'a> {
    let mut choices = row![
        labelled("Open today", Ui::Date(app.today()), Kind::Primary),
        labelled("Details", Ui::Open(chore.key), Kind::Outline)
    ]
    .spacing(6);
    if let Some(gap) = chore.last_gap {
        choices = choices.push(labelled(
            format!("Last gap · {}", gap.strftime("%b %-d")),
            Ui::Date(gap),
            Kind::Quiet,
        ));
    }
    let mut body = column![
        small(library::archive(app, chore.key.archive)),
        heading(&chore.title, 20),
        small(caption(chore)),
        choices.wrap().vertical_spacing(4)
    ]
    .spacing(8);
    if chore.returns > 0 {
        let times = if chore.returns == 1 {
            "once".into()
        } else {
            format!("{} times", chore.returns)
        };
        body = body.push(small(format!(
            "You picked this up again {times} after a break."
        )));
    } else if chore.gaps > 0 {
        body = body.push(small(
            "Your next check-in counts. Past gaps can stay as they are.",
        ));
    }
    container(body)
        .width(Fill)
        .padding(16)
        .style(styles::surface)
        .into()
}

/// Match the history buttons' column widths, including padding and the trailing chevron.
fn dates<'a>(app: &App, report: &Report, count: usize) -> View<'a> {
    let recent = &report.days[report.days.len().saturating_sub(count)..];
    let (Some(first), Some(last)) = (recent.first(), recent.last()) else {
        return space::vertical().height(0).into();
    };
    let period = small(format!(
        "{} to {}  ·  Totals for {} days",
        first.date.strftime("%b %-d"),
        last.date.strftime("%b %-d"),
        report.days.len()
    ))
    .width(Fill);
    let mut dates = Row::new().width(Fill);
    let today = app.today();
    for day in recent {
        let weekday = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]
            [day.date.weekday().to_monday_zero_offset() as usize];
        let number = day.date.day().to_string();
        let label = if day.date == today {
            heading(number, 13).color(app.ink().accent)
        } else {
            small(number)
        };
        dates = dates.push(
            column![small(weekday).size(11), label]
                .align_x(Center)
                .width(Fill),
        );
    }
    let contents: View = if app.size.width < 770. {
        column![period, dates].spacing(8).into()
    } else {
        row![period, dates, space::horizontal().width(16)]
            .spacing(12)
            .align_y(Center)
            .into()
    };
    container(contents).padding([0, 6]).width(Fill).into()
}

/// Show recent days side by side and keep totals tied to the selected range.
pub fn overview<'a>(app: &'a App, report: &'a Report) -> View<'a> {
    let rows = &report.chores.rows;
    let add = action(
        icon::plus(),
        "Add chore",
        Ui::New(Creation::Chore),
        Kind::Quiet,
    );
    let head = row![heading("Chore check-ins", 17).width(Fill), add].align_y(Center);
    let mut body = column![head].spacing(6);
    if rows.is_empty() && !report.chores.more {
        body=body.push(small("No chores in this range. Try one small action after something you already do, like stretching after breakfast."));
    } else {
        let n = report
            .days
            .len()
            .min(if app.size.width < 480. { 7 } else { 14 });
        body = body.push(dates(app, report, n));
        let index = app.chore_page(rows.len());
        for chore in rows.iter().skip(index * CHORES).take(CHORES) {
            let label = column![
                heading(chore.title.as_str(), 15)
                    .wrapping(text::Wrapping::None)
                    .height(21),
                small(format!(
                    "{}  ·  {}",
                    library::archive(app, chore.key.archive),
                    caption(chore)
                ))
            ]
            .spacing(3)
            .width(Fill);
            let recent = &chore.marks[chore.marks.len().saturating_sub(n)..];
            let strip = canvas(Strip(recent)).width(Fill).height(26);
            let contents: View = if app.size.width < 770. {
                column![label, strip].spacing(5).into()
            } else {
                row![
                    label,
                    container(strip).width(iced::Length::FillPortion(1)),
                    icon::chevron_right().size(16)
                ]
                .spacing(12)
                .align_y(Center)
                .into()
            };
            body = body.push(
                button(contents)
                    .width(Fill)
                    .clip(true)
                    .padding([8, 6])
                    .style(styles::button(Kind::Quiet))
                    .on_press(Ui::Chore(Some(chore.key))),
            );
        }
        if rows.len() > CHORES {
            let total = rows.len().div_ceil(CHORES);
            body = body.push(
                row![
                    super::pager::step(true, false, index.checked_sub(1).map(Ui::ChoresPage)),
                    small(format!("Chores · Page {} of {total}", index + 1)),
                    super::pager::step(
                        false,
                        false,
                        (index + 1 < total).then_some(Ui::ChoresPage(index + 1))
                    )
                ]
                .align_y(Center)
                .spacing(10),
            );
        }
        if report.chores.more {
            body = body.push(
                small("Some chores are hidden. Filter by archive or shorten the range.")
                    .color(app.ink().warning),
            );
        }
        body = body
            .push(space::vertical().height(2))
            .push(legend())
            .push(small(
                "A gap is a past scheduled day with no check-in. Partial days count as checked in.",
            ));
    }
    container(body)
        .padding(14)
        .width(Fill)
        .style(styles::surface)
        .into()
}

/// Match the exact shape and color of each chart state.
pub fn legend<'a>() -> View<'a> {
    let mut labels = Row::new().spacing(12);
    for mark in &[
        Mark::Done,
        Mark::Partial,
        Mark::Gap,
        Mark::Open,
        Mark::Planned,
        Mark::Skipped,
        Mark::Paused,
        Mark::Rest,
    ] {
        labels = labels.push(
            row![
                canvas(Strip(std::slice::from_ref(mark)))
                    .width(20)
                    .height(20),
                small(mark.label())
            ]
            .spacing(3)
            .align_y(Center),
        );
    }
    labels.wrap().vertical_spacing(5).into()
}
