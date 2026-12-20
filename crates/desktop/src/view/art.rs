//! A quiet glass-and-water illustration derived from the book mark's palette.

use crate::app::events::Ui;
use iced::{
    Color, Point, Rectangle, Renderer, Theme, color, mouse,
    widget::canvas::{self, Frame, Geometry, Path, Stroke},
};

/// Normalized curves scale with the window. Geometry is cached until the bounds change.
pub struct Water;

impl canvas::Program<Ui> for Water {
    type State = canvas::Cache;

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        vec![state.draw(renderer, bounds.size(), |frame| {
            for (height, lift, color) in [
                (0.72, 0.20, color!(0xFFFFFF).scale_alpha(0.30)),
                (0.77, 0.12, color!(0x55D2C9).scale_alpha(0.32)),
                (0.83, -0.24, color!(0x108EAA).scale_alpha(0.45)),
                (0.87, 0.19, color!(0x036B99).scale_alpha(0.34)),
                (0.92, -0.14, color!(0x095B75).scale_alpha(0.48)),
            ] {
                wave(frame, height, lift, color);
            }
            let w = frame.width();
            let h = frame.height();
            for (x, y, r) in [
                (0.12, 0.20, 19.),
                (0.17, 0.16, 5.),
                (0.81, 0.28, 36.),
                (0.90, 0.20, 7.),
                (0.18, 0.76, 11.),
                (0.25, 0.82, 26.),
                (0.72, 0.68, 8.),
                (0.14, 0.43, 6.),
                (0.88, 0.82, 17.),
            ] {
                let center = Point::new(x * w, y * h);
                let circle = Path::circle(center, r);
                frame.fill(&circle, Color::WHITE.scale_alpha(0.08));
                frame.stroke(
                    &circle,
                    Stroke::default()
                        .with_color(Color::WHITE.scale_alpha(0.5))
                        .with_width(1.),
                );
                frame.fill(
                    &Path::circle(
                        Point::new(center.x - r * 0.32, center.y - r * 0.49),
                        r * 0.13,
                    ),
                    Color::WHITE.scale_alpha(0.82),
                );
            }
        })]
    }
}

/// Two opposite control points give each translucent band a different horizon.
fn wave(frame: &mut Frame, height: f32, lift: f32, color: Color) {
    let w = frame.width();
    let h = frame.height();
    let path = Path::new(|p| {
        p.move_to(Point::new(0., height * h));
        p.bezier_curve_to(
            Point::new(w * 0.39, (height + lift) * h),
            Point::new(w * 0.73, (height - lift) * h),
            Point::new(w, (height - lift * 0.34) * h),
        );
        p.line_to(Point::new(w, h));
        p.line_to(Point::new(0., h));
        p.close();
    });
    frame.fill(&path, color);
    frame.stroke(
        &path,
        Stroke::default()
            .with_color(Color::WHITE.scale_alpha(0.4))
            .with_width(1.),
    );
}
