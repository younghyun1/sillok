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

/// Always distinguish gaps from rest, skips and pauses, including in monochrome.
pub(super) fn paint(
    frame: &mut canvas::Frame,
    ink: Ink,
    area: Rectangle,
    mark: Mark,
    day: Option<i8>,
) {
    use canvas::{Path, Stroke};
    let (bg, fg) = match mark {
        Mark::Done => (ink.accent, ink.on_accent),
        Mark::Partial => (ink.tint, ink.accent),
        Mark::Gap => (ink.warning.scale_alpha(0.14), ink.warning),
        Mark::Open => (ink.tint, ink.accent),
        Mark::Planned => (ink.paper, ink.soft),
        Mark::Paused | Mark::Skipped => (ink.sidebar, ink.soft),
        Mark::Rest => (ink.line.scale_alpha(0.27), ink.soft),
    };
    let mut center = area.center();
    let size = Size::new((area.width - 4.).max(1.), (area.height - 4.).max(1.));
    let path = Path::rounded_rectangle(Point::new(area.x + 2., area.y + 2.), size, 4.0.into());
    frame.fill(&path, bg);
    let mut r = (size.width.min(size.height) * 0.27).min(6.);
    if let Some(day) = day {
        // Keep the mark legible on the smallest scrollable cells, even for two-digit dates.
        let middle = center.y;
        center.x = area.x + area.width * 0.74;
        r = r.min(area.width * 0.15);
        frame.fill_text(canvas::Text {
            content: day.to_string(),
            position: Point::new(
                area.x + area.width * (if mark == Mark::Rest { 0.5 } else { 0.34 }),
                middle,
            ),
            color: fg,
            size: if area.width >= 42. { 13. } else { 11. }.into(),
            align_x: text::Alignment::Center,
            align_y: iced::alignment::Vertical::Center,
            ..Default::default()
        });
    }
    let pt = |x: f32, y: f32| Point::new(center.x + r * x, center.y + r * y);
    let stroke = Stroke::default().with_width(1.6).with_color(fg);
    match mark {
        Mark::Done => frame.stroke(
            &Path::new(|p| {
                p.move_to(pt(-0.9, 0.));
                p.line_to(pt(-0.22, 0.65));
                p.line_to(pt(0.95, -0.65));
            }),
            stroke,
        ),
        Mark::Gap => {
            frame.stroke(&path, stroke.with_width(1.));
            frame.stroke(&Path::line(pt(-0.6, -0.6), pt(0.6, 0.6)), stroke);
            frame.stroke(&Path::line(pt(-0.6, 0.6), pt(0.6, -0.6)), stroke);
        }
        Mark::Open => frame.stroke(&Path::circle(center, r * 0.8), stroke),
        Mark::Partial => {
            frame.stroke(&Path::circle(center, r * 0.85), stroke);
            frame.fill_rectangle(pt(-0.55, -0.6), Size::new(0.58 * r, 1.2 * r), fg);
        }
        Mark::Paused => {
            for x in [-0.35, 0.35] {
                frame.stroke(&Path::line(pt(x, -0.7), pt(x, 0.7)), stroke);
            }
        }
        Mark::Skipped => frame.stroke(&Path::line(pt(-0.65, 0.7), pt(0.65, -0.7)), stroke),
        Mark::Planned => frame.fill(&Path::circle(center, r * 0.38), fg),
        Mark::Rest => {}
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
                .and_then(|p| self.hit(p, bounds))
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
        let hover = cursor.position_in(bounds).and_then(|p| self.hit(p, bounds));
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
            let number = (self.rows.len() <= 91
                || (step >= 36. && hover.is_some_and(|v| v.date == day.date)))
            .then_some(day.date.day());
            paint(&mut frame, ink, cell, mark, number);
            if hover.is_some_and(|v| v.date == day.date) || day.date == self.today {
                frame.stroke_rectangle(
                    Point::new(cell.x + 0.5, cell.y + 0.5),
                    Size::new(step - 1., PITCH - 1.),
                    canvas::Stroke::default()
                        .with_width(1.5)
                        .with_color(ink.text),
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
