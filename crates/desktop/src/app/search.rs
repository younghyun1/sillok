//! Keep one search return point and a stable top-row anchor across asynchronous list reloads.
use super::{
    events::{Message, Panel, Ui},
    model::App,
};
use iced::{
    Task,
    widget::operation::{self, AbsoluteOffset},
};
use sillok_core::client::{Cursor, Page, Pane, Query, Ref};
use sillok_forms::edit::Creation;
use std::collections::BTreeSet;

/// Store only IDs and the original bounded predicates. Header permissions are checked again on read.
pub struct Origin {
    query: Query,
    cursors: Vec<Option<Cursor>>,
    selected: Option<Ref>,
    bulk: BTreeSet<Ref>,
    rail: usize,
    anchor: Anchor,
}

#[derive(Default)]
pub struct Anchor {
    top: Option<Ref>,
    row: usize,
    fraction: f32,
}

impl Anchor {
    fn at(page: Option<&Page>, height: f32, offset: f32) -> Self {
        let Some(page) = page else {
            return Self::default();
        };
        let offset = offset.max(0.);
        let row = super::viewport::at(page, height, offset);
        let top = page.items.get(row).map(|card| card.key);
        let start = super::viewport::top(page, height, row);
        Self {
            top,
            row,
            fraction: (offset - start) / height,
        }
    }

    /// A missing top row falls back to the same index. A deleted tail cannot leave a blank page.
    fn apply(self, page: &Page, height: f32) -> f32 {
        let row = match page
            .items
            .iter()
            .position(|item| Some(item.key) == self.top)
        {
            Some(position) => position,
            None => self.row.min(page.items.len().saturating_sub(1)),
        };
        if page.items.is_empty() {
            0.
        } else {
            super::viewport::top(page, height, row) + height * self.fraction
        }
    }
}

impl App {
    /// The entry point survives repeated shortcuts and paging through search results.
    pub(super) fn start_search(&mut self, global: bool) -> Task<Message> {
        if self.search.is_none() {
            self.search = Some(Box::new(Origin {
                query: self.query.clone(),
                cursors: std::mem::take(&mut self.cursors),
                selected: self.selected,
                bulk: std::mem::take(&mut self.bulk),
                rail: self.rail,
                anchor: Anchor::at(self.page.as_ref(), self.row_height(), self.offset),
            }));
        }
        if global {
            self.query.pane = Pane::Search;
            self.query.archive = None;
            self.clear_filters();
        }
        self.offset = 0.;
        self.anchor = None;
        self.rail = 0;
        self.panel = Panel::Main;
        self.query.after = None;
        self.cursors.clear();
        Task::batch([self.fetch(), operation::focus("search"), scroll(0.)])
    }

    pub(super) fn end_search(&mut self) -> Task<Message> {
        let Some(saved) = self.search.take() else {
            return Task::none();
        };
        self.park();
        self.query = saved.query;
        self.cursors = saved.cursors;
        self.selected = saved.selected;
        self.bulk = saved.bulk;
        self.rail = saved.rail;
        self.panel = Panel::Main;
        if self.query.pane != Pane::Insights {
            self.anchor = Some(saved.anchor);
        }
        self.fetch()
    }

    /// Keep the same top row when a change of density introduces a second line of text.
    pub(super) fn reflow_rows(&mut self, previous: f32, task: Task<Message>) -> Task<Message> {
        let Some(page) = self.page.as_ref() else {
            return task;
        };
        let height = self.row_height();
        if previous == height || self.offset == 0. {
            return task;
        }
        self.offset = Anchor::at(Some(page), previous, self.offset).apply(page, height);
        Task::batch([task, scroll(self.offset)])
    }

    /// Restore after mounting the new scrollable. Intervening inserts move the viewport with its row.
    pub(super) fn anchor_page(&mut self, page: &Page) -> Task<Message> {
        let height = self.row_height();
        let anchor = match self.anchor.take() {
            Some(explicit) => explicit,
            None if self.page.is_some() && self.offset > 0. => {
                Anchor::at(self.page.as_ref(), height, self.offset)
            }
            None => return Task::none(),
        };
        self.offset = anchor.apply(page, self.height_for(Some(page)));
        scroll(self.offset)
    }
}

fn scroll(y: f32) -> Task<Message> {
    operation::scroll_to("items", AbsoluteOffset { x: 0., y })
}

/// The same closed vocabulary powers keyboard submission and the visible menu.
pub fn commands(text: &str) -> impl Iterator<Item = (&'static str, Ui)> {
    let term = text.trim_start_matches('>').trim().to_ascii_lowercase();
    [
        ("New task", Ui::New(Creation::Task)),
        ("New chore", Ui::New(Creation::Chore)),
        ("Log work", Ui::New(Creation::Log)),
        ("Today", Ui::Nav(Pane::Today)),
        ("Upcoming", Ui::Nav(Pane::Upcoming)),
        ("History", Ui::Nav(Pane::Journal)),
        ("Recently edited items", Ui::Nav(Pane::History)),
        ("Insights", Ui::Nav(Pane::Insights)),
        ("Organize", Ui::Panel(Panel::Organize)),
        ("Settings", Ui::Panel(Panel::Settings)),
        ("Lock vault", Ui::Panel(Panel::ConfirmLock)),
    ]
    .into_iter()
    .filter(move |(name, _)| name.to_ascii_lowercase().contains(&term))
}
