//! Fixed-height navigation. Older helpers still support adjacent cursor reads.
use super::page_width::Layout;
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
    widget::{button::Status, container, pick_list, responsive, row, space, text},
};
use sillok_core::client::Page;

/// Compatibility for cursor responses without a count.
fn step<'a>(back: bool, intent: Option<Ui>) -> View<'a> {
    let (name, glyph) = if back {
        ("Previous page", icon::chevron_left())
    } else {
        ("Next page", icon::chevron_right())
    };
    button(container(glyph.size(16)).center(20))
        .name(name)
        .padding([6, 7])
        .style(styles::button(Kind::Outline))
        .on_press_maybe(intent)
        .into()
}

/// The compact layout fits the inner pane even while the inspector or timeline is open.
pub fn list<'a>(app: &'a App, page: &Page) -> View<'a> {
    if let Some(position) = page.pagination {
        return numbered(
            position,
            Some(app.query.limit),
            Some(app.page_input.as_str()),
            !app.loading && !app.busy && app.bulk.is_empty() && app.panel == Panel::Main,
            Ui::JumpPage,
            Ui::PageSize,
        );
    }
    let number = app.cursors.number();
    let previous = !app.cursors.is_empty();
    let next = page.next.is_some();
    let limit = app.query.limit;
    let enabled = !app.loading && !app.busy;
    let line = row![
        step(true, (enabled && previous).then_some(Ui::Previous)),
        heading(format!("Page {number}"), 13),
        step(false, (enabled && next).then_some(Ui::Next)),
        space::horizontal(),
        pick_list(SIZES, Some(limit), Ui::PageSize)
            .style(styles::picker)
            .text_size(13)
            .padding([6, 8]),
    ]
    .align_y(Center)
    .spacing(5);
    container(line).height(38).width(Fill).into()
}

/// Inspector activity has its own position and never changes the main list.
pub fn history(app: &App) -> View<'_> {
    let current = &app.history;
    numbered(
        current.position,
        Some(current.limit),
        None,
        !current.loading,
        |n| Ui::History(Turn::Page(n)),
        |n| Ui::History(Turn::Size(n)),
    )
}

pub fn visible(app: &App, page: &Page) -> bool {
    page.pagination.is_some()
        || app.panel == Panel::Main
            && app.bulk.is_empty()
            && (app.query.after.is_some()
                || page.next.is_some()
                || (!page.items.is_empty() || !page.timeline.is_empty())
                    && (!matches!(app.query.pane, sillok_core::client::Pane::Today)
                        || page.items.len() >= 16))
}

/// Number buttons have fixed widths. Reserve both edges even when an action is disabled.
pub fn numbered<'a>(
    position: sillok_core::paging::Pagination,
    limit: Option<u16>,
    entry: Option<&'a str>,
    enabled: bool,
    jump: impl Fn(u32) -> Ui + Copy + 'a,
    resize: impl Fn(u16) -> Ui + Copy + 'a,
) -> View<'a> {
    let controls = responsive(move |size| {
        let current = position.number;
        let total = position.pages;
        let bar = Layout::fit(size.width, total, limit.is_some(), entry.is_some());
        let control = |name, glyph: View<'a>, target| {
            button(container(glyph).center(Fill))
                .width(bar.key)
                .height(32)
                .padding(0)
                .name(name)
                .style(styles::button(if target == current {
                    Kind::Muted
                } else {
                    Kind::Quiet
                }))
                .on_press_maybe((enabled && target != current).then(|| jump(target)))
        };
        let mut line = row![
            control("First page", icon::chevrons_left().size(15).into(), 1),
            control(
                "Previous page",
                icon::chevron_left().size(15).into(),
                current.saturating_sub(1).max(1)
            )
        ]
        .spacing(bar.gap)
        .align_y(Center);
        for n in position.window(bar.slots) {
            let active = current == n;
            line = line.push(
                button(container(text(n.to_string()).size(13)).center(Fill))
                    .width(bar.width)
                    .height(32)
                    .padding(0)
                    .toggle(active)
                    .style(move |theme, status| {
                        // A selected page is inert but remains the strongest visual anchor.
                        let kind = if active { Kind::Primary } else { Kind::Quiet };
                        let status = if status == Status::Disabled {
                            Status::Active
                        } else {
                            status
                        };
                        styles::button(kind)(theme, status)
                    })
                    .on_press_maybe((enabled && !active).then(|| jump(n))),
            );
        }
        line = line
            .push(control(
                "Next page",
                icon::chevron_right().size(15).into(),
                current.saturating_add(1).min(total),
            ))
            .push(control(
                "Last page",
                icon::chevrons_right().size(15).into(),
                total,
            ))
            .push(space::horizontal());
        if let Some(value) = entry.filter(|_| bar.jump) {
            let target = match value.parse::<u32>() {
                Ok(n) if enabled => n.clamp(1, total.max(1)),
                _ => current,
            };
            line = line.push(
                container(
                    named("Go to page", &current.to_string(), value, Ui::PageInput)
                        .on_submit(jump(target)),
                )
                .width(54.),
            );
        }
        if bar.total {
            line = line.push(container(small(format!("of {total}")).size(12)).width(bar.label));
        }
        if let Some(value) = limit.filter(|_| bar.size) {
            line = line.push(
                pick_list(SIZES, Some(value), resize)
                    .style(styles::picker)
                    .text_size(13)
                    .padding([6, 8])
                    .width(67.),
            );
        }
        line.into()
    });
    container(controls)
        .height(crate::app::viewport::PAGER)
        .width(Fill)
        .into()
}
