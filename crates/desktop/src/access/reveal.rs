//! Bring the current keyboard stop into view, including in a scrollable panel without an explicit ID.
use iced::{
    Rectangle, Vector,
    advanced::widget::{
        Id, Operation,
        operation::{Focusable, Outcome, Scrollable, scrollable::AbsoluteOffset},
    },
};

#[derive(Clone, Copy)]
struct Viewport {
    index: usize,
    top: f32,
    bottom: f32,
    translation: f32,
}

#[derive(Default)]
pub struct Reveal {
    index: usize,
    pending: Option<Viewport>,
    current: Option<Viewport>,
    target: Option<(usize, f32)>,
}

impl Operation<()> for Reveal {
    fn traverse(&mut self, next: &mut dyn FnMut(&mut dyn Operation<()>)) {
        let before = self.current;
        if let Some(viewport) = self.pending.take() {
            self.current = Some(viewport)
        }
        next(self);
        self.current = before;
    }

    fn scrollable(
        &mut self,
        _: Option<&Id>,
        bounds: Rectangle,
        _: Rectangle,
        offset: Vector,
        _: &mut dyn Scrollable,
    ) {
        self.index += 1;
        self.pending = Some(Viewport {
            index: self.index,
            top: bounds.y,
            bottom: bounds.y + bounds.height,
            translation: offset.y,
        });
    }

    fn focusable(&mut self, _: Option<&Id>, bounds: Rectangle, state: &mut dyn Focusable) {
        let Some(v) = self.current else { return };
        if !state.is_focused() {
            return;
        }
        let top = bounds.y - v.translation - 4.;
        let bottom = bounds.y + bounds.height - v.translation + 4.;
        let delta = if top < v.top {
            top - v.top
        } else if bottom > v.bottom {
            bottom - v.bottom
        } else {
            return;
        };
        self.target = Some((v.index, (v.translation + delta).max(0.)));
    }

    fn finish(&self) -> Outcome<()> {
        match self.target {
            Some((index, y)) => Outcome::Chain(Box::new(Move { index, at: 0, y })),
            None => Outcome::Some(()),
        }
    }
}

struct Move {
    index: usize,
    at: usize,
    y: f32,
}
impl Operation<()> for Move {
    fn traverse(&mut self, next: &mut dyn FnMut(&mut dyn Operation<()>)) {
        next(self);
    }
    fn scrollable(
        &mut self,
        _: Option<&Id>,
        _: Rectangle,
        _: Rectangle,
        _: Vector,
        state: &mut dyn Scrollable,
    ) {
        self.at += 1;
        if self.at == self.index {
            state.scroll_to(AbsoluteOffset {
                x: None,
                y: Some(self.y),
            });
        }
    }
    fn finish(&self) -> Outcome<()> {
        Outcome::Some(())
    }
}
