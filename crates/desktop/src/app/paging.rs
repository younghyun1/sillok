//! Keep page numbers independent of display order and the number of retained cursors.
use super::{
    events::{Panel, Ui},
    model::App,
};
use sillok_core::client::{Cursor, Pane};
use std::collections::VecDeque;

pub const SIZES: [u16; 5] = [16, 32, 48, 64, 128];
pub const CHORES: usize = 6;
const KEEP: usize = 1024;

/// A sparse calendar page may yield fewer items than requested. Count transitions, not rows.
/// Only cursor keys survive navigation. The first page is always reachable, even after eviction.
pub struct Trail<T = Cursor> {
    recent: VecDeque<Option<T>>,
    dropped: usize,
}

impl<T> Default for Trail<T> {
    fn default() -> Self {
        Self {
            recent: VecDeque::new(),
            dropped: 0,
        }
    }
}

impl<T> Trail<T> {
    pub fn number(&self) -> usize {
        self.dropped
            .saturating_add(self.recent.len())
            .saturating_add(1)
    }

    pub fn is_empty(&self) -> bool {
        self.recent.is_empty()
    }

    pub fn clear(&mut self) {
        self.recent.clear();
        self.dropped = 0;
    }

    pub fn push(&mut self, cursor: Option<T>) {
        if self.recent.len() == KEEP {
            self.recent.pop_front();
            self.dropped = self.dropped.saturating_add(1);
        }
        self.recent.push_back(cursor);
    }

    pub fn last(&self) -> Option<Option<T>>
    where
        T: Copy,
    {
        self.recent.back().copied()
    }

    pub fn pop(&mut self) -> Option<Option<T>> {
        self.recent.pop_back()
    }
}

impl App {
    /// Never turn the pane underneath a dialog or reuse a stale cursor while a read is pending.
    pub(super) fn turn(&mut self, intent: &Ui) -> bool {
        if self.panel != Panel::Main
            || self.loading
            || self.query.pane == Pane::Insights
            || !self.bulk.is_empty()
            || self.page.is_none()
        {
            return false;
        }
        match intent {
            Ui::FirstPage if self.query.after.is_some() => self.first_page(),
            Ui::PageSize(limit) if SIZES.contains(limit) && *limit != self.query.limit => {
                self.query.limit = *limit;
                self.first_page();
            }
            Ui::Next => match self.page.as_ref().and_then(|page| page.next) {
                Some(next) if Some(next) != self.query.after => {
                    self.cursors.push(self.query.after);
                    self.query.after = Some(next);
                }
                _ => return false,
            },
            Ui::Previous => match self.cursors.pop() {
                Some(cursor) => self.query.after = cursor,
                None => return false,
            },
            _ => return false,
        }
        true
    }

    pub fn first_page(&mut self) {
        self.cursors.clear();
        self.query.after = None;
    }

    /// Clamp after changes to the report so deleting its last chore cannot strand a blank page.
    pub fn chore_page(&self, count: usize) -> usize {
        self.chore_index.min(count.saturating_sub(1) / CHORES)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_lists_preserve_numbers_after_bounded_history_evicts_older_cursors() {
        let mut trail: Trail = Trail::default();
        for _ in 0..KEEP + 9 {
            trail.push(None);
        }
        assert_eq!(trail.number(), KEEP + 10);
        for _ in 0..KEEP {
            assert_eq!(trail.pop(), Some(None));
        }
        assert!(trail.pop().is_none());
        assert_eq!(trail.number(), 10);
        trail.clear();
        assert_eq!(trail.number(), 1);
    }
}
