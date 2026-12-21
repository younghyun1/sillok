//! Shared visual vocabulary for compact chore strips and interactive report calendars.
use crate::controls::palette::Ink;
use iced::{
    Point, Rectangle, Size,
    widget::{canvas, text},
};
use sillok_core::chores::Mark;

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
