//! Disclosure affects the current page only. A layout choice survives locking, branch IDs do not.

use super::{
    events::{Message, Panel},
    model::App,
    search::Anchor,
};
use iced::Task;
use sillok_core::{
    client::{Card, Pane, Ref},
    outline::{Branch, MAX_BRANCHES, Outline},
};

#[derive(Clone, Copy)]
pub enum Action {
    Layout { flat: bool },
    Show(Ref, Option<u32>),
    CollapseAll,
    Walk(bool),
}

/// Rebuild from the displayed page. A collapsed or repaged subtree cannot reopen stale descendants.
fn edited(rows: &[Card], index: usize, number: Option<u32>) -> Option<Outline> {
    let Some(target) = rows.get(index) else {
        return None;
    };
    let Some(node) = target.node else { return None };
    if node.children == 0 || node.page.map(|p| p.number) == number {
        return None;
    }
    let mut expanded = Vec::new();
    let mut inside = false;
    for (i, row) in rows.iter().enumerate() {
        let Some(child) = row.node else { continue };
        if i == index {
            inside = true;
            if let Some(number) = number {
                expanded.push(Branch {
                    key: target.key,
                    number,
                });
            }
            continue;
        }
        if inside && child.depth > node.depth {
            continue;
        }
        inside = false;
        if let Some(page) = child.page {
            expanded.push(Branch {
                key: row.key,
                number: page.number,
            });
        }
    }
    Some(Outline {
        preview: false,
        expanded,
    })
}

impl App {
    /// Preserve a saved view's grouping and never bury a search match under a collapsed row.
    pub(super) fn align_outline(&mut self) {
        let pane = self.query.pane;
        let flat = match pane {
            Pane::Today => self.preferences.flat_today,
            _ => self.preferences.flat_list,
        };
        if self.query.supports_outline() && self.search.is_none() && !flat {
            self.query
                .outline
                .get_or_insert_with(|| Outline::initial(pane));
        } else {
            self.query.outline = None;
        }
    }

    /// Retain the outgoing rows until the new page arrives. Only layout switches restart at page one.
    pub(super) fn outline(&mut self, action: Action) -> Task<Message> {
        if self.panel != Panel::Main
            || self.loading
            || self.busy
            || !self.bulk.is_empty()
            || !self.query.supports_outline()
            || self.search.is_some()
        {
            return Task::none();
        }
        if let Action::Layout { flat } = action {
            let preference = match self.query.pane {
                Pane::Today => &mut self.preferences.flat_today,
                _ => &mut self.preferences.flat_list,
            };
            if flat == *preference {
                return Task::none();
            }
            *preference = flat;
            self.first_page();
            self.anchor = None;
            self.turning = true;
            return Task::batch([self.fetch(), self.persist_preferences()]);
        }
        let Some(page) = &self.page else {
            return Task::none();
        };
        if self.query.outline.is_none() {
            return Task::none();
        }
        let next = match action {
            Action::Walk(right) => return self.walk_branch(right),
            Action::Show(key, number) => {
                let Some(index) = page.items.iter().position(|row| row.key == key) else {
                    return Task::none();
                };
                let next = match edited(&page.items, index, number) {
                    Some(value) => value,
                    None => return Task::none(),
                };
                if next.expanded.len() > MAX_BRANCHES {
                    return self.toast("Collapse a branch before opening another.", None);
                }
                self.selected = Some(key);
                next
            }
            Action::CollapseAll => {
                if let Some(at) = page.items.iter().position(|r| Some(r.key) == self.selected) {
                    self.selected = page.items[..=at]
                        .iter()
                        .rev()
                        .find(|r| r.node.is_some_and(|n| n.depth == 0))
                        .map(|r| r.key);
                }
                Outline::default()
            }
            Action::Layout { .. } => return Task::none(),
        };
        self.anchor = Some(Anchor::at(Some(page), self.row_height(), self.offset));
        self.query.outline = Some(next);
        self.turning = true;
        self.fetch()
    }

    /// Right opens or enters a branch. Left closes it or returns to its visible parent.
    fn walk_branch(&mut self, right: bool) -> Task<Message> {
        let Some(page) = &self.page else {
            return Task::none();
        };
        let Some((index, row)) = page
            .items
            .iter()
            .enumerate()
            .find(|(_, row)| Some(row.key) == self.selected)
        else {
            return Task::none();
        };
        let Some(node) = row.node else {
            return Task::none();
        };
        if right {
            if node.page.is_some() {
                return self.focus_index(index + 1);
            }
            return self.outline(Action::Show(row.key, Some(1)));
        }
        if node.page.is_some() {
            return self.outline(Action::Show(row.key, None));
        }
        if node.depth > 0
            && let Some(parent) = page.items[..index].iter().rposition(|other| {
                other.key.archive == row.key.archive && Some(other.key.item) == row.parent
            })
        {
            return self.focus_index(parent);
        }
        Task::none()
    }
}

#[cfg(test)]
#[path = "outline_tests.rs"]
mod tests;
