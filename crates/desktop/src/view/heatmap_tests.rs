//! A cell opens its own day even when the visible month crosses a year or week boundary.

use super::heatmap::Grid;
use iced::{Point, Rectangle};
use jiff::civil::date;
use sillok_core::client::Day;

/// Exercise every cell, both week starts and the empty leading and trailing positions.
#[test]
fn every_calendar_cell_opens_its_planned_day() -> Result<(), jiff::Error> {
    let first = date(2026, 12, 30); // Wednesday.
    let mut next = first;
    let mut days = Vec::with_capacity(365);
    for _ in 0..365 {
        days.push(Day {
            date: next,
            counts: Default::default(),
            work: 0,
        });
        next = match next.tomorrow() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
    }
    for sunday in [false, true] {
        for count in [0, 7, 28, 29, 30, 31, 32, 91, 365] {
            let rows = &days[..count];
            let grid = Grid {
                rows,
                marks: None,
                sunday,
                today: first,
            };
            for width in [260., 1280.] {
                let bounds = Rectangle::with_size(grid.size(width));
                let leading = 2 + usize::from(sunday);
                let weeks = (leading + count).div_ceil(7);
                let short = count <= 31;
                assert_eq!(grid.weekday(0), if sunday { "Sun" } else { "Mon" });
                let columns = if short { 7 } else { weeks };
                let pitch = bounds.width / columns as f32;
                for pos in 0..weeks * 7 {
                    let (x, y) = if short {
                        (pos % 7, pos / 7)
                    } else {
                        (pos / 7, pos % 7)
                    };
                    let point = Point::new(pitch * (x as f32 + 0.5), 24. + 30. * (y as f32 + 0.5));
                    let expected = pos.checked_sub(leading).and_then(|i| rows.get(i));
                    assert_eq!(
                        grid.hit(point, bounds).map(|v| v.date),
                        expected.map(|v| v.date)
                    );
                }
                for point in [
                    Point::new(64., 20.),
                    Point::new(-1., 39.),
                    Point::new(bounds.width, 39.),
                    Point::new(64., bounds.height),
                ] {
                    assert!(grid.hit(point, bounds).is_none());
                }
            }
        }
    }
    Ok(())
}

/// Neighboring cells use the same pointer icon. They still need independent redraws.
#[test]
fn hover_follows_the_pointer_across_interior_days() {
    use crate::app::events::Ui;
    use iced::{
        event::Status,
        mouse,
        widget::canvas::{Event, Program},
        window::RedrawRequest,
    };
    let rows = (1..=28)
        .map(|day| Day {
            date: date(2026, 6, day),
            counts: Default::default(),
            work: 0,
        })
        .collect::<Vec<_>>();
    let grid = Grid {
        rows: &rows,
        marks: None,
        sunday: false,
        today: rows[0].date,
    };
    let bounds = Rectangle::new(Point::new(80., 50.), grid.size(350.));
    let mut state = Default::default();
    let mut motion = |x: f32, y: f32| {
        let position = Point::new(80. + x, 50. + y);
        grid.update(
            &mut state,
            &Event::Mouse(mouse::Event::CursorMoved { position }),
            bounds,
            mouse::Cursor::Available(position),
        )
        .map(|action| action.into_inner())
    };
    for (x, y, changed) in [
        (25., 69., true),
        (75., 69., true),
        (77., 70., false),
        (125., 69., true),
        (125., 99., true),
        (125., 12., true),
        (150., 10., false),
        (175., 69., true),
        (-1., 69., true),
    ] {
        let change = motion(x, y);
        if changed {
            assert!(
                matches!(
                    change,
                    Some((None, RedrawRequest::NextFrame, Status::Ignored))
                ),
                "missed hover at {x}, {y}"
            );
        } else {
            assert!(change.is_none());
        }
    }
    let cursor = mouse::Cursor::Available(Point::new(205., 119.));
    let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
    let action = grid.update(&mut state, &press, bounds, cursor);
    assert!(
        matches!(action.map(|a| a.into_inner()), Some((Some(Ui::Date(day)), _, Status::Captured)) if day == date(2026, 6, 10))
    );
    assert_eq!(state, Some(date(2026, 6, 10)));
    let left = Event::Mouse(mouse::Event::CursorLeft);
    let clear = grid.update(&mut state, &left, bounds, cursor);
    assert!(matches!(
        clear.map(|a| a.into_inner()),
        Some((None, RedrawRequest::NextFrame, Status::Ignored))
    ));
    assert_eq!(state, None);
    assert!(grid.update(&mut state, &left, bounds, cursor).is_none());
}
