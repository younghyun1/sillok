//! Fixed-height navigation. A cursor cannot promise a global total for a changing list.
use crate::{
    access::widgets::button,
    app::{
        events::{Panel, Ui},
        history::Turn,
        model::App,
        paging::SIZES,
    },
    controls::{
        parts::*,
        styles::{self, Kind},
    },
    icon,
};
use iced::{
    Center, Fill,
    widget::{container, pick_list, responsive, row, space, text},
};
use sillok_core::client::Page;

/// Keep the button's hit area stable at the ends of the list.
pub fn step<'a>(back: bool, wide: bool, intent: Option<Ui>) -> View<'a> {
    let (name, glyph) = if back {
        ("Previous page", icon::chevron_left())
    } else {
        ("Next page", icon::chevron_right())
    };
    let body: View = if wide {
        if back {
            row![glyph.size(15), text("Previous").size(13)]
                .align_y(Center)
                .spacing(4)
                .into()
        } else {
            row![text("Next").size(13), glyph.size(15)]
                .align_y(Center)
                .spacing(4)
                .into()
        }
    } else {
        container(glyph.size(16)).center(20).into()
    };
    let kind = if intent.is_none() {
        Kind::Muted
    } else {
        Kind::Outline
    };
    button(body)
        .name(name)
        .padding([6, 7])
        .style(styles::button(kind))
        .on_press_maybe(intent)
        .into()
}

/// The compact layout fits the inner pane even while the inspector or timeline is open.
pub fn list<'a>(app: &App, page: &Page) -> View<'a> {
    let number = app.cursors.number();
    let previous = !app.cursors.is_empty();
    let next = page.next.is_some();
    let limit = app.query.limit;
    let enabled = !app.loading && !app.busy;
    bar(number, previous, next, limit, enabled, false)
}

/// Inspector activity has its own cursor and never changes the main list.
pub fn history<'a>(app: &App) -> View<'a> {
    let current = &app.history;
    bar(
        current.trail.number(),
        !current.trail.is_empty(),
        current.more,
        current.limit,
        !current.loading,
        true,
    )
}

fn bar<'a>(
    number: usize,
    previous: bool,
    next: bool,
    limit: u16,
    enabled: bool,
    history: bool,
) -> View<'a> {
    let controls = responsive(move |size| {
        let wide = size.width >= 465.;
        let action = move |turn: Turn| {
            if history {
                Ui::History(turn)
            } else {
                match turn {
                    Turn::Next => Ui::Next,
                    Turn::Previous => Ui::Previous,
                    Turn::First => Ui::FirstPage,
                    Turn::Size(n) => Ui::PageSize(n),
                }
            }
        };
        let mut bar = row![].align_y(Center).spacing(5);
        if number > 2 {
            bar = bar.push(glyph(
                icon::chevrons_left(),
                "First page",
                action(Turn::First),
            ));
        }
        bar = bar
            .push(step(
                true,
                wide,
                (enabled && previous).then_some(action(Turn::Previous)),
            ))
            .push(container(heading(format!("Page {number}"), 13)).padding([0, 4]))
            .push(step(
                false,
                wide,
                (enabled && next).then_some(action(Turn::Next)),
            ))
            .push(space::horizontal());
        if size.width >= 325. {
            bar = bar.push(small("Per page").size(12));
        }
        bar.push(
            pick_list(SIZES, Some(limit), move |n| action(Turn::Size(n)))
                .text_size(13)
                .padding([6, 8]),
        )
        .into()
    });
    container(controls).height(36).width(Fill).into()
}

pub fn visible(app: &App, page: &Page) -> bool {
    app.panel == Panel::Main
        && app.bulk.is_empty()
        && (app.query.after.is_some()
            || page.next.is_some()
            || (!page.items.is_empty() || !page.timeline.is_empty())
                && (!matches!(app.query.pane, sillok_core::client::Pane::Today)
                    || page.items.len() >= 16))
}
