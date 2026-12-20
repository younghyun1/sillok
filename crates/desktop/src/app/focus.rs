//! Move focus on virtual task pages and on the variable-height activity list.
use super::{
    events::{Message, Panel},
    model::App,
};
use iced::{
    Task,
    widget::operation::{self, AbsoluteOffset},
};
use sillok_core::client::{Pane, Ref};

/// Reveal controls after the focus chain has selected the new target.
pub(super) fn step(reverse: bool) -> Task<Message> {
    let focus = if reverse {
        operation::focus_previous()
    } else {
        operation::focus_next()
    };
    focus.chain(crate::access::session::reveal())
}

impl App {
    /// Scroll the focused row into view using the same arithmetic as the virtual renderer.
    pub fn focus_row(&mut self, step: i8) -> Task<Message> {
        if self.panel != Panel::Main {
            return Task::none();
        }
        if self.query.pane == Pane::Journal {
            return super::focus::step(step < 0);
        }
        let page = match &self.page {
            Some(v) if !v.items.is_empty() => v,
            _ => return Task::none(),
        };
        let index = match page.items.iter().position(|r| Some(r.key) == self.selected) {
            Some(i) => i
                .saturating_add_signed(isize::from(step))
                .min(page.items.len() - 1),
            None => 0,
        };
        self.selected = page.items.get(index).map(|r| r.key);
        let h = self.row_height();
        let top = super::viewport::top(page, h, index);
        let bottom = super::viewport::top(page, h, index + 1);
        let height = (self.size.height - 290.).max(h);
        if top >= self.offset && bottom <= self.offset + height {
            return Task::none();
        }
        self.offset = if top < self.offset {
            top
        } else {
            bottom - height
        };
        operation::scroll_to(
            "items",
            AbsoluteOffset {
                x: 0.,
                y: self.offset,
            },
        )
    }

    /// Shift extends selection only across visible rows. The archive boundary is checked again on commit.
    pub fn select(&mut self, key: Ref, range: bool) {
        if range && let Some(page) = &self.page {
            let start = page.items.iter().position(|r| Some(r.key) == self.selected);
            let end = page.items.iter().position(|r| r.key == key);
            if let (Some(a), Some(b)) = (start, end) {
                self.bulk
                    .extend(page.items[a.min(b)..=a.max(b)].iter().map(|v| v.key));
            }
        } else if !self.bulk.remove(&key) {
            self.bulk.insert(key);
        }
        self.selected = Some(key);
    }
}
