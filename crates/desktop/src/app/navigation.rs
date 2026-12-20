//! Navigation keeps independent archive, predicate and calendar filters.

use super::{
    events::{Message, Panel, Ui},
    jobs::{Job, later},
    model::App,
};
use iced::{
    Task,
    widget::operation::{self, AbsoluteOffset},
};
use jiff::SignedDuration;
use sillok::local::api::Request;
use sillok_core::client::{Pane, Ref};

impl App {
    /// Clear structural predicates without broadening the archive scope.
    pub fn clear_filters(&mut self) {
        self.query.only = None;
        self.query.category = None;
        self.query.view = None;
        self.query.parent = None;
    }

    /// Reset keyset navigation on a scope change.
    pub fn navigate(&mut self, intent: Ui) -> Task<Message> {
        self.error = None;
        self.search_revision += 1;
        let mut reset = true;
        if self.search.is_some() && matches!(intent, Ui::Clear) {
            return self.end_search();
        }
        if matches!(
            intent,
            Ui::Nav(_)
                | Ui::View(_)
                | Ui::Group(..)
                | Ui::Trend(_)
                | Ui::Children(_)
                | Ui::Scope(_)
        ) {
            self.query.text.clear();
            self.search = None;
            self.query.area = Default::default();
        }
        self.anchor = None;
        match intent {
            Ui::Nav(pane) => {
                self.query.pane = pane;
                self.query.date = self.today();
                self.query.text.clear();
                self.clear_filters();
            }
            Ui::Group(archive, id) => {
                self.clear_filters();
                self.query.archive = Some(archive);
                self.query.category = Some(id);
                self.query.pane = Pane::All;
            }
            Ui::Trend(key) => {
                self.clear_filters();
                self.query.pane = Pane::Insights;
                self.query.archive = Some(key.archive);
                self.query.text.clear();
                self.query.only = Some(key);
            }
            Ui::Children(key) => {
                self.clear_filters();
                self.query.parent = Some(key);
                self.query.archive = Some(key.archive);
                self.query.pane = Pane::All;
            }
            Ui::View(key) => {
                self.clear_filters();
                self.query.view = Some(key);
                self.query.archive = None;
                self.query.pane = Pane::All;
            }
            Ui::Scope(id) => {
                self.clear_filters();
                self.query.archive = id;
            }
            Ui::Clear => {
                self.clear_filters();
                self.query.text.clear();
            }
            Ui::ToggleSearch(all) => return self.start_search(all),
            Ui::Area(area) => {
                self.query.area = area;
            }
            Ui::Search(text) => {
                if self.search.is_none() {
                    return Task::none();
                }
                self.park();
                self.bulk.clear();
                self.query.text = text;
                self.query.after = None;
                self.cursors.clear();
                self.offset = 0.;
                self.revision += 1;
                if self.query.text.starts_with('>') {
                    self.loading = false;
                    return Task::none();
                }
                return later(105, Message::Search(self.search_revision));
            }
            Ui::Date(day) => {
                self.query.date = day;
                self.query.pane = Pane::Today;
            }
            Ui::Day(delta) => {
                self.query.date = match self
                    .query
                    .date
                    .checked_add(SignedDuration::from_hours(24 * i64::from(delta)))
                {
                    Ok(value) => value,
                    Err(_) => return self.fail("Date is outside the supported range."),
                };
            }
            Ui::Today => {
                self.query.only = None;
                self.query.date = self.today();
                self.query.pane = Pane::Today;
            }
            Ui::InsightDays(days) => self.days = days.clamp(1, 366),
            Ui::Next => {
                let Some(next) = self.page.as_ref().and_then(|p| p.next) else {
                    return Task::none();
                };
                if self.cursors.len() == 32 {
                    self.cursors.remove(0);
                }
                self.cursors.push(self.query.after);
                self.query.after = Some(next);
                reset = false;
            }
            Ui::Previous => {
                self.query.after = match self.cursors.pop() {
                    Some(cursor) => cursor,
                    None => None,
                };
                reset = false;
            }
            _ => return Task::none(),
        }
        if reset {
            self.cursors.clear();
            self.query.after = None;
        }
        self.panel = Panel::Main;
        self.bulk.clear();
        self.park();
        self.rail = 0;
        self.earlier = false;
        self.offset = 0.;
        Task::batch([
            self.fetch(),
            operation::scroll_to("items", AbsoluteOffset { x: 0., y: 0. }),
        ])
    }

    /// Ask for a single bounded review page. Discard late replies on navigation.
    pub fn reviews(&mut self, before: Option<i64>) -> Task<Message> {
        self.review_before = before;
        self.review_revision = self.review_revision.wrapping_add(1);
        self.call(
            Job::Reviews(self.review_revision),
            Request::Conflicts {
                archive: self.query.archive,
                before,
            },
        )
    }

    /// Drawer and sheet navigation remains usable at narrow widths.
    pub fn panel(&mut self, panel: Panel) -> Task<Message> {
        self.panel = panel;
        self.error = None;
        match panel {
            Panel::Reminders => {
                self.reminders = None;
                return self.reminders();
            }
            Panel::Review => {
                self.reviews.clear();
                return self.reviews(None);
            }
            Panel::Share => {
                self.share.choose(self.target());
                return self.connections();
            }
            Panel::Settings => {
                self.log.clear();
                self.log_revision = self.log_revision.wrapping_add(1);
                return Task::batch([
                    self.call(Job::Diagnostics, Request::Diagnostics),
                    self.call(Job::Security, Request::Security),
                ]);
            }
            Panel::Editor => return self.show_editor(),
            Panel::Organize => self.organizer.archive = Some(self.target()),
            _ => {}
        }
        Task::none()
    }

    /// Escape backs out one level. Unsaved input remains recoverable.
    pub fn back(&mut self) -> Task<Message> {
        if self.error.take().is_some() {
            return Task::none();
        }
        match self.panel {
            Panel::Reminders => {
                self.reminders = None;
                self.panel = Panel::Main;
            }
            Panel::Review => {
                self.reviews.clear();
                self.panel = Panel::Main;
            }
            Panel::Share => {
                if self.share.confirm.take().is_none() {
                    self.share = Default::default();
                    self.panel = Panel::Main;
                }
            }
            Panel::Snooze => self.return_from_delay(),
            Panel::ConfirmDelete => self.panel = Panel::Editor,
            Panel::Main if self.search.is_some() => return self.navigate(Ui::Clear),
            Panel::Main => self.bulk.clear(),
            Panel::Editor => {
                self.panel = Panel::Main;
                if self.editor.as_ref().is_none_or(|e| !e.dirty) {
                    self.editor = None;
                    self.history.clear();
                }
                return self.flush();
            }
            _ => self.panel = Panel::Main,
        }
        Task::none()
    }

    /// Scroll the focused row into view using the same arithmetic as the virtual renderer.
    pub fn focus_row(&mut self, step: i8) -> Task<Message> {
        if self.panel != Panel::Main {
            return Task::none();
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
