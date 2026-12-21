//! Keep weekday labels outside the horizontal viewport, including at high zoom.

use super::heatmap::{Grid, PITCH, TOP};
use crate::controls::{
    parts::{View, heading, small},
    styles,
};
use iced::{
    Center, Fill,
    widget::{
        canvas, column, container, responsive, row, scrollable,
        scrollable::{Direction, Scrollbar},
        space,
    },
};

/// Use the actual inner viewport. Sidebar visibility and zoom change its width independently.
pub(super) fn view(grid: Grid<'_>, months: bool) -> View<'_> {
    if months && !grid.short() {
        return cards(grid);
    }
    let height = grid.size(0.).height;
    let days = responsive(move |viewport| {
        let size = grid.size(viewport.width);
        let cells = canvas(grid).width(size.width).height(height);
        if size.width <= viewport.width + 0.5 {
            return cells.into();
        }
        scrollable(cells)
            .width(Fill)
            .height(height + 14.)
            .direction(Direction::Horizontal(Scrollbar::new().width(6)))
            .anchor_right()
            .into()
    });
    let frame = container(days).width(Fill).height(height + 14.);
    if grid.short() {
        return frame.into();
    }
    let mut names = column![space::vertical().height(TOP)].width(38.);
    for i in 0..7 {
        names = names.push(
            small(grid.weekday(i))
                .size(12)
                .height(PITCH)
                .align_y(Center),
        );
    }
    row![names, frame].into()
}

/// Keep a month's weeks horizontal. Split mark slices at the same offsets as the civil dates.
fn cards(grid: Grid<'_>) -> View<'_> {
    let mut months = iced::widget::Row::new().spacing(12);
    let mut start = 0;
    while let Some(first) = grid.rows.get(start) {
        let count = grid.rows[start..]
            .iter()
            .take_while(|d| d.date.month() == first.date.month())
            .count();
        let end = start + count;
        let part = Grid {
            rows: &grid.rows[start..end],
            marks: grid.marks.and_then(|marks| marks.get(start..end)),
            ..grid
        };
        let title = heading(first.date.strftime("%B %Y").to_string(), 14);
        let calendar = canvas(part).width(Fill).height(TOP + PITCH * 6.);
        months = months.push(
            container(column![title, calendar].spacing(7))
                .width(282)
                .padding(9)
                .style(styles::surface),
        );
        start = end;
    }
    months.wrap().vertical_spacing(12).into()
}
