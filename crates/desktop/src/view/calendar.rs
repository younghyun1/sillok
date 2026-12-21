//! Keep weekday labels outside the horizontal viewport, including at high zoom.

use super::heatmap::{Grid, PITCH, TOP};
use crate::controls::parts::{View, small};
use iced::{
    Center, Fill,
    widget::{
        canvas, column, container, responsive, row, scrollable,
        scrollable::{Direction, Scrollbar},
        space,
    },
};

/// Use the actual inner viewport. Sidebar visibility and zoom change its width independently.
pub(super) fn view(grid: Grid<'_>) -> View<'_> {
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
