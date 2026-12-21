//! Keep page numbers independent of display order and the number of retained cursors.
use super::{
    events::{Message, Panel, Ui},
    model::App,
};
use iced::Task;
use sillok_core::client::{Cursor, Page, Pane};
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

    pub fn pop(&mut self) -> Option<Option<T>> {
        self.recent.pop_back()
    }
}

impl App {
    /// Never turn the pane underneath a dialog or reuse a stale cursor while a read is pending.
    pub(super) fn turn(&mut self, intent: &Ui) -> bool {
        if self.panel != Panel::Main
            || self.loading
            || self.busy
            || self.query.pane == Pane::Insights
            || !self.bulk.is_empty()
            || self.page.is_none()
        {
            return false;
        }
        if let Some(position) = self.page.as_ref().and_then(|page| page.pagination) {
            let target = match intent {
                Ui::FirstPage => 1,
                Ui::Next if position.number < position.pages => position.number + 1,
                Ui::Previous if position.number > 1 => position.number - 1,
                Ui::JumpPage(number) => (*number).clamp(1, position.pages.max(1)),
                Ui::PageSize(limit) if SIZES.contains(limit) && *limit != self.query.limit => {
                    self.query.limit = *limit;
                    self.first_page();
                    return true;
                }
                _ => return false,
            };
            self.page_input.clear();
            if target == position.number {
                return false;
            }
            self.cursors.clear();
            self.query.after = None;
            self.query.outline = None;
            self.query.number = (target > 1).then_some(target);
            return true;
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

    /// Keep the last selection if still present and move focus to its nearest sibling on removal.
    pub fn received_page(&mut self, page: Page) -> Task<Message> {
        self.loading = false;
        if self.turning {
            self.turning = false;
            self.park();
            if self.anchor.is_none() {
                self.anchor = Some(super::search::Anchor::default());
                self.rail = 0;
                self.earlier = false;
                self.offset = 0.;
            }
        }
        if let Some(position) = page.pagination {
            self.query.number = (position.number > 1).then_some(position.number);
        }
        let gone = if self.query.pane == Pane::Journal {
            page.timeline.is_empty()
        } else {
            page.items.is_empty()
        };
        if gone
            && page.next.is_none()
            && self.query.after.is_some()
            && self.panel == Panel::Main
            && !self.cursors.is_empty()
        {
            self.bulk.clear();
            self.page = Some(page);
            return self.navigate(super::events::Ui::Previous);
        }
        let index = self.page.as_ref().and_then(|p| {
            p.items
                .iter()
                .position(|row| Some(row.key) == self.selected)
        });
        if self.panel != Panel::Editor && !page.items.iter().any(|v| Some(v.key) == self.selected) {
            let at = match index {
                Some(i) => i.min(page.items.len().saturating_sub(1)),
                None => 0,
            };
            self.selected = page.items.get(at).map(|c| c.key);
        }
        self.bulk
            .retain(|key| page.items.iter().any(|v| v.key == *key));
        self.cache.loaded(&self.query, 0, self.now);
        let task = self.anchor_page(&page);
        self.page = Some(page);
        task
    }

    pub fn first_page(&mut self) {
        self.page_input.clear();
        self.turning = false;
        self.query.outline = None;
        self.query.number = None;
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
