//! Hit testing and drawing for the calendar grid.

use crate::{
    app::events::Ui,
    controls::palette::{Ink, colors},
};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme, mouse, widget::canvas};
use sillok_core::{
    analytics::{Cell, Summary},
    client::Day,
};

/// Use ordinal day position rather than elapsed seconds across DST changes.
pub(super) struct Grid<'a> {
    pub(super) rows: &'a [Day],
    pub(super) sunday: bool,
}

impl Grid<'_> {
    /// Align the starting partial week to an explicit weekday.
    fn leading(&self) -> usize {
        match self.rows.first() {
            Some(day) => {
                (day.date.weekday().to_monday_zero_offset() as usize + usize::from(self.sunday)) % 7
            }
            None => 0,
        }
    }
    /// Hit testing uses the same geometry as painting.
    fn pitch(&self, bounds: Rectangle) -> Size {
        let weeks = (self.rows.len() + self.leading()).div_ceil(7).max(1);
        Size::new(bounds.width / weeks as f32, bounds.height / 7.)
    }

    /// Ignore clicks in leading and trailing padding.
    fn hit(&self, point: Point, bounds: Rectangle) -> Option<&Day> {
        let pitch = self.pitch(bounds);
        let i = (point.x / pitch.width) as usize * 7 + (point.y / pitch.height) as usize;
        i.checked_sub(self.leading())
            .and_then(|index| self.rows.get(index))
    }
}

impl canvas::Program<Ui> for Grid<'_> {
    type State = ();

    fn update(
        &self,
        _: &mut (),
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Ui>> {
        if matches!(
            event,
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
        ) {
            return cursor
                .position_in(bounds)
                .and_then(|point| self.hit(point, bounds))
                .map(|day| canvas::Action::publish(Ui::Date(day.date)).and_capture());
        }
        None
    }

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let ink = colors(theme);
        let pitch = self.pitch(bounds);
        let size = Size::new((pitch.width - 3.).max(1.), pitch.height - 3.);
        let leading = self.leading();
        let hover = cursor
            .position_in(bounds)
            .and_then(|point| self.hit(point, bounds));
        for (i, day) in self.rows.iter().enumerate() {
            let idx = i + leading;
            let x = (idx / 7) as f32 * pitch.width + 1.;
            let y = (idx % 7) as f32 * pitch.height + 1.;
            let point = Point::new(x, y);
            frame.fill_rectangle(point, size, shade(ink, day.counts));
            if matches!(day.counts.cell(), Cell::Skipped | Cell::Paused) {
                frame.fill_rectangle(
                    Point::new(x, y + size.height * 0.5),
                    Size::new(size.width, 1.),
                    ink.soft,
                );
            }
            if hover.is_some_and(|v| v.date == day.date) || day.counts.cell() == Cell::Missed {
                let color = if day.counts.cell() == Cell::Missed {
                    ink.warning
                } else {
                    ink.text
                };
                frame.stroke_rectangle(
                    point,
                    size,
                    canvas::Stroke::default().with_width(1.).with_color(color),
                );
            }
        }
        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        _: &(),
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if cursor.is_over(bounds) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }
}

/// A day without a denominator is never shown as a miss.
pub(super) fn shade(ink: Ink, s: Summary) -> Color {
    match s.percent() {
        Some(0) => ink.warning.scale_alpha(0.15),
        Some(v) => ink.accent.scale_alpha(0.18 + v as f32 * 0.0082),
        None if s.upcoming > 0 => ink.tint,
        None => ink.line.scale_alpha(0.52),
    }
}
