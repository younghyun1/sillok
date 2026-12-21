//! Date labels, painting and hit tests share one civil-day grid.
use crate::{
    app::events::Ui,
    controls::palette::{Ink, colors},
};
use iced::{
    Color, Point, Rectangle, Renderer, Size, Theme, mouse,
    widget::{canvas, text},
};
use sillok_core::{analytics::Summary, chores::Mark, client::Day};

/// A read-only view into the current report, reused when the layout width changes.
#[derive(Clone, Copy)]
pub(super) struct Grid<'a> {
    pub(super) rows: &'a [Day],
    pub(super) marks: Option<&'a [Mark]>,
    pub(super) sunday: bool,
    pub(super) today: jiff::civil::Date,
}

pub(super) const TOP: f32 = 24.;
pub(super) const PITCH: f32 = 30.;

impl Grid<'_> {
    /// Align each column to the selected start of week.
    fn leading(&self) -> usize {
        match self.rows.first() {
            Some(day) => {
                (day.date.weekday().to_monday_zero_offset() as usize + usize::from(self.sunday)) % 7
            }
            None => 0,
        }
    }

    fn weeks(&self) -> usize {
        (self.rows.len() + self.leading()).div_ceil(7).max(1)
    }

    /// Short ranges use a conventional weekday header. Longer ranges grow horizontally.
    pub(super) fn short(&self) -> bool {
        self.rows.len() <= 31
    }

    /// Week labels and cells must use the same local week start.
    pub(super) fn weekday(&self, index: usize) -> &'static str {
        ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
            [(index + 7 - usize::from(self.sunday)) % 7]
    }

    /// Reserve room for a two-digit day and its completion symbol.
    pub fn size(&self, available: f32) -> Size {
        let (cols, rows) = if self.short() {
            (7, self.weeks())
        } else {
            (self.weeks(), 7)
        };
        let pitch = if self.short() {
            (available / 7.).clamp(34., 58.)
        } else if self.rows.len() > 91 {
            (available / cols as f32).clamp(20., 30.)
        } else {
            (available / cols as f32).clamp(38., 48.)
        };
        Size::new(pitch * cols as f32, TOP + PITCH * rows as f32)
    }

    fn step(&self, bounds: Rectangle) -> f32 {
        bounds.width
            / if self.short() {
                7.
            } else {
                self.weeks() as f32
            }
    }

    /// Ignore labels and alignment cells outside the requested date range.
    pub(super) fn hit(&self, point: Point, bounds: Rectangle) -> Option<&Day> {
        if point.x < 0. || point.y < TOP || point.x >= bounds.width || point.y >= bounds.height {
            return None;
        }
        let x = (point.x / self.step(bounds)) as usize;
        let y = ((point.y - TOP) / PITCH) as usize;
        let i = if self.short() { y * 7 + x } else { x * 7 + y };
        i.checked_sub(self.leading())
            .and_then(|idx| self.rows.get(idx))
    }
}

impl canvas::Program<Ui> for Grid<'_> {
    type State = Option<jiff::civil::Date>;

    /// The pointer icon is the same over every date. Invalidate only when the hovered date changes.
    fn update(
        &self,
        hover: &mut Self::State,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Ui>> {
        let date = match event {
            canvas::Event::Mouse(mouse::Event::CursorLeft)
            | canvas::Event::Window(iced::window::Event::Unfocused) => None,
            _ => cursor
                .position_in(bounds)
                .and_then(|p| self.hit(p, bounds))
                .map(|day| day.date),
        };
        let changed = *hover != date;
        *hover = date;
        if matches!(
            event,
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
        ) {
            return date.map(|day| canvas::Action::publish(Ui::Date(day)).and_capture());
        }
        if changed
            && !matches!(
                event,
                canvas::Event::Window(iced::window::Event::RedrawRequested(_))
            )
        {
            return Some(canvas::Action::request_redraw());
        }
        None
    }

    fn draw(
        &self,
        hover: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let ink = colors(theme);
        let step = self.step(bounds);
        let mut label = |s: &str, x, y| {
            frame.fill_text(canvas::Text {
                content: s.into(),
                position: Point::new(x, y),
                color: ink.soft,
                size: 12.into(),
                align_x: text::Alignment::Center,
                align_y: iced::alignment::Vertical::Center,
                ..Default::default()
            })
        };
        if self.short() {
            for i in 0..7 {
                label(self.weekday(i), (i as f32 + 0.5) * step, TOP * 0.5);
            }
        }
        let leading = self.leading();
        let mut month = 0;
        if !self.short() {
            for (i, day) in self.rows.iter().enumerate() {
                if day.date.month() != month {
                    month = day.date.month();
                    let col = (i + leading) / 7;
                    if i > 0 || day.date.day() <= 22 {
                        label(
                            &day.date.strftime("%b").to_string(),
                            (col as f32 + 0.5) * step,
                            TOP * 0.5,
                        );
                    }
                }
            }
        }
        for (i, day) in self.rows.iter().enumerate() {
            let idx = i + leading;
            let (x, y) = if self.short() {
                (idx % 7, idx / 7)
            } else {
                (idx / 7, idx % 7)
            };
            let cell = Rectangle {
                x: step * x as f32,
                y: TOP + PITCH * y as f32,
                width: step,
                height: PITCH,
            };
            let mark = match self.marks.and_then(|m| m.get(i)) {
                Some(mark) => *mark,
                None => {
                    let mut value = Mark::Rest;
                    value.record(day.counts, day.date < self.today, false);
                    value
                }
            };
            let hovered = *hover == Some(day.date);
            let number =
                (self.rows.len() <= 91 || (step >= 36. && hovered)).then_some(day.date.day());
            super::marks::paint(&mut frame, ink, cell, mark, number);
            if hovered || day.date == self.today {
                frame.stroke_rectangle(
                    Point::new(cell.x + 1., cell.y + 1.),
                    Size::new(step - 2., PITCH - 2.),
                    canvas::Stroke::default()
                        .with_width(if hovered { 2. } else { 1. })
                        .with_color(if hovered { ink.text } else { ink.accent }),
                );
            }
        }
        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        _: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if cursor
            .position_in(bounds)
            .and_then(|p| self.hit(p, bounds))
            .is_some()
        {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }
}

/// The hourly distribution uses a continuous completion scale.
pub(super) fn shade(ink: Ink, s: Summary) -> Color {
    match s.percent() {
        Some(0) => ink.warning.scale_alpha(0.15),
        Some(v) => ink.accent.scale_alpha(0.18 + v as f32 * 0.0082),
        None if s.upcoming > 0 => ink.tint,
        None => ink.line.scale_alpha(0.52),
    }
}
