//! Fixed-size disclosure targets and a stable title column for a virtualized outline.
use super::tree::{ARROW, Guides, indent};
use crate::{
    access::widgets::button,
    app::{
        events::{Panel, Ui},
        model::App,
        outline::Action,
    },
    controls::{
        parts::*,
        styles::{self, Kind},
    },
    icon,
};
use iced::{
    Center, Fill,
    widget::{column, container, row, space, stack, text, tooltip},
};
use sillok_core::{
    client::{Card, Page},
    outline::Node,
    paging::Pagination,
};

/// Only top-level items consume a place on the numbered page.
pub(super) fn summary(app: &App, page: &Page) -> String {
    let count = page
        .items
        .iter()
        .filter(|row| row.node.is_none_or(|n| n.depth == 0))
        .count();
    if let Some(p) = page.pagination
        && p.pages > 1
    {
        let first = (p.number - 1) * u32::from(app.query.limit) + 1;
        let last = first.saturating_add(count.saturating_sub(1) as u32);
        if app.size.width < 520. {
            return format!("{first}–{last} / {}", p.total);
        }
        return format!("{first}–{last} of {} top-level", p.total);
    }
    format!("{count} top-level")
}

/// The collapse target stays mounted as the user opens and closes branches.
pub(super) fn layout<'a>(app: &App, page: &Page) -> View<'a> {
    let current = app.query.outline.is_some();
    let enabled = !app.loading && !app.busy && app.panel == Panel::Main;
    let tab = |label: &'static str, flat: bool| {
        let active = current != flat;
        button(text(label).size(13).center())
            .padding([5, 9])
            .height(30)
            .toggle(active)
            .style(styles::button(if active {
                Kind::Active
            } else {
                Kind::Quiet
            }))
            .on_press_maybe(enabled.then_some(Ui::Outline(Action::Layout { flat })))
    };
    let open = current
        && page
            .items
            .iter()
            .any(|c| c.node.is_some_and(|n| n.page.is_some()));
    let collapse = button(container(icon::fold_vertical().size(16)).center(30))
        .name("Collapse all branches")
        .padding(0)
        .style(styles::button(Kind::Quiet))
        .on_press_maybe((enabled && open).then_some(Ui::Outline(Action::CollapseAll)));
    row![
        tooltip(collapse, small("Collapse all"), tooltip::Position::Bottom).style(styles::surface),
        tab("Tree", false),
        tab("List", true)
    ]
    .align_y(Center)
    .spacing(3)
    .into()
}

/// Lay a single accessible disclosure button over the vertical and horizontal branches.
pub(super) fn disclosure<'a>(app: &App, card: &'a Card, node: Node) -> View<'a> {
    let offset = indent(node.depth, app.size.width);
    let width = if node.children >= 1000 { 62. } else { 46. };
    let height = app.row_height() * app.motion.height(card.key);
    let lines = View::new(Guides {
        node,
        window: app.size.width,
        width: offset + width,
        height,
        pager: false,
    });
    if node.children == 0 {
        return lines;
    }
    let open = node.page.is_some();
    let (arrow, name) = if open {
        (icon::chevron_down(), "Collapse subtasks")
    } else {
        (icon::chevron_right(), "Expand subtasks")
    };
    let action = Action::Show(card.key, (!open).then_some(1));
    let target = button(
        container(
            row![
                container(arrow.size(16)).center_x(ARROW),
                text(node.children).size(12)
            ]
            .align_y(Center),
        )
        .center_y(Fill),
    )
    .padding(0)
    .width(width)
    .height(28)
    .name(name)
    .context(&card.title)
    .expanded(open)
    .style(styles::button(if open {
        Kind::Active
    } else {
        Kind::Muted
    }))
    .on_press_maybe(
        (!app.loading && !app.busy && app.bulk.is_empty() && app.panel == Panel::Main)
            .then_some(Ui::Outline(action)),
    );
    let target = row![space::horizontal().width(offset), target];
    stack![lines, container(target).center_y(height)].into()
}

/// Filtered and chronological results name their parent even when it lives on a different page.
pub(super) fn title<'a>(app: &App, card: &'a Card, select: Ui) -> View<'a> {
    let mut title = if card.node.is_some_and(|node| node.children > 0) {
        heading(card.title.as_str(), 15)
    } else {
        text(card.title.as_str()).size(15)
    }
    .width(Fill);
    let wrapped = app.row_height() > 40.;
    let content: View<'a> = if let Some(parent) = &card.parent_title {
        let caption = row![
            icon::corner_down_right().size(11).color(app.ink().soft),
            small(parent.as_str())
                .size(12)
                .wrapping(text::Wrapping::None)
                .width(Fill)
        ]
        .spacing(4)
        .align_y(Center);
        column![
            title.wrapping(text::Wrapping::None).line_height(1.05),
            caption
        ]
        .into()
    } else {
        if wrapped {
            title = title
                .wrapping(text::Wrapping::WordOrGlyph)
                .height(38)
                .align_y(Center);
        } else {
            title = title.wrapping(text::Wrapping::None);
        }
        title.into()
    };
    button(content)
        .width(Fill)
        .padding([if card.parent_title.is_some() { 0 } else { 5 }, 2])
        .clip(true)
        .style(styles::button(Kind::Quiet))
        .on_press(select)
        .into()
}

/// Use the same numbered controls for branches and roots. Their positions are independent.
pub(super) fn pager<'a>(app: &App, card: &'a Card, page: Pagination) -> View<'a> {
    let enabled = app.panel == Panel::Main && !app.loading && !app.busy && app.bulk.is_empty();
    let key = card.key;
    let pages = super::pager::numbered(
        page,
        None,
        None,
        enabled,
        move |number| Ui::Outline(Action::Show(key, Some(number))),
        |_| Ui::Press,
    );
    let Some(node) = card.node else {
        return pages;
    };
    let width = indent(node.depth, app.size.width) + ARROW;
    let guides = View::new(Guides {
        node,
        width,
        window: app.size.width,
        height: crate::app::viewport::PAGER,
        pager: true,
    });
    let mut line = row![guides].spacing(6).align_y(Center);
    if app.size.width - width >= 550. {
        line = line.push(small("Subtasks").size(12));
    }
    line.push(pages).into()
}
