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
use sillok::local::api::Request;
use sillok_core::client::Pane;

impl App {
    /// Clear structural predicates without broadening the archive scope.
    pub fn clear_filters(&mut self) {
        self.query.only = None;
        self.report_end = None;
        self.query.category = None;
        self.query.view = None;
        self.query.parent = None;
    }

    /// Reset keyset navigation on a scope change.
    pub fn navigate(&mut self, intent: Ui) -> Task<Message> {
        let turning = matches!(
            intent,
            Ui::FirstPage | Ui::JumpPage(_) | Ui::PageSize(_) | Ui::Next | Ui::Previous
        );
        if turning && !self.turn(&intent) {
            return Task::none();
        }
        self.error = None;
        self.search_revision += 1;
        let inspect_day = self.query.pane == Pane::Insights
            && matches!(intent, Ui::Date(_))
            && self.size.width < 820.;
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
            Ui::Journal(day) => self.query.pane = if day { Pane::Journal } else { Pane::History },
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
            Ui::Chore(only) => {
                // Preserve the selected archive and filters on the round trip.
                if let Some(end) = self.report_end.take() {
                    self.query.date = end;
                }
                self.query.only = only;
                self.query.pane = Pane::Insights;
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
                self.first_page();
                self.offset = 0.;
                self.revision += 1;
                if self.query.text.starts_with('>') {
                    self.loading = false;
                    return Task::none();
                }
                return later(105, Message::Search(self.search_revision));
            }
            Ui::Date(day) => {
                if self.query.pane == Pane::Insights && self.query.only.is_some() {
                    self.report_end = Some(self.query.date);
                }
                self.query.date = day;
                if !matches!(self.query.pane, Pane::Journal | Pane::Upcoming) {
                    self.query.pane = Pane::Today;
                }
            }
            Ui::Day(delta) => {
                self.query.date = match super::dates::step(self.query.date, i64::from(delta)) {
                    Some(value) => value,
                    None => return self.fail("Date is outside the supported range."),
                };
            }
            Ui::Today => {
                self.query.only = None;
                self.report_end = None;
                self.query.date = self.today();
                if !matches!(self.query.pane, Pane::Journal | Pane::Upcoming) {
                    self.query.pane = Pane::Today;
                }
            }
            Ui::InsightDays(days) => {
                self.days = days.clamp(1, 366);
            }
            Ui::FirstPage | Ui::JumpPage(_) | Ui::PageSize(_) | Ui::Next | Ui::Previous => {}
            _ => return Task::none(),
        }
        if !turning {
            self.first_page();
            if !matches!(intent, Ui::Chore(_) | Ui::Date(_)) {
                self.chore_index = 0;
            }
        }
        self.panel = if inspect_day {
            Panel::Timeline
        } else {
            Panel::Main
        };
        self.bulk.clear();
        if turning {
            // Leave the outgoing rows and scroll offset mounted until the replacement is ready.
            self.turning = true;
            return self.fetch();
        }
        self.park();
        self.rail = 0;
        self.earlier = false;
        self.offset = 0.;
        Task::batch([
            self.fetch(),
            operation::scroll_to("items", AbsoluteOffset { x: 0., y: 0. }),
            operation::scroll_to("insights", AbsoluteOffset { x: 0., y: 0. }),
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
        if panel == Panel::Bulk {
            self.parents.clear();
        }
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
        if self.parents.open && matches!(self.panel, Panel::Editor | Panel::Bulk) {
            return self.parent_event(super::parents::Pick::Toggle);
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
            Panel::Organize if self.organizer.parent_search.is_some() => {
                self.organizer.parent_search = None
            }
            Panel::Snooze => self.return_from_delay(),
            Panel::ConfirmDelete => self.panel = Panel::Editor,
            Panel::Main if self.search.is_some() => return self.navigate(Ui::Clear),
            Panel::Main => self.bulk.clear(),
            Panel::Editor => {
                self.panel = Panel::Main;
                if self.editor.as_ref().is_none_or(|e| !e.dirty) {
                    self.editor = None;
                    self.load_fields();
                    self.history.clear();
                }
                return self.flush();
            }
            _ => self.panel = Panel::Main,
        }
        Task::none()
    }
}
