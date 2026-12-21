//! Refresh visible data on demand, after a helper commit or at a relevant wall-clock boundary.

use super::{
    cache::{self, Content},
    events::{Message, Panel},
    jobs::{Job, later},
    model::App,
    preferences::Preferences,
};
use iced::Task;
use jiff::Timestamp;
use sillok::local::api::{Request, State};
use sillok_core::client::{Draft, Page, Pane};
use uuid::Uuid;

impl App {
    /// State and preferences both come from the same authenticated local owner.
    pub fn metadata(&mut self, state: Box<State>) -> Task<Message> {
        if self
            .session
            .as_ref()
            .is_some_and(|old| old.generation > state.generation)
        {
            return self.watch();
        }
        if let Some(old) = &self.session {
            if (old.profile, old.account, old.device)
                != (state.profile, state.account, state.device)
            {
                return self.locked();
            }
            if old.generation != state.generation {
                self.cache.clear();
            }
            if old.archives.iter().any(|prior| {
                !state.archives.iter().any(|a| {
                    prior.scope.archive == a.scope.archive
                        && prior.scope.stream == a.scope.stream
                        && prior.role <= a.role
                })
            }) {
                return self.restrict(state);
            }
        }
        let first = self.session.is_none();
        self.session = Some(state);
        self.busy = if first { false } else { self.busy };
        if first {
            self.gate = Default::default();
            self.error = None;
            return Task::batch([
                self.call(Job::Settings, Request::Resume(self.reserved(false))),
                self.call(Job::RestoreDraft, Request::Resume(self.reserved(true))),
                self.call(Job::Diagnostics, Request::Diagnostics),
                self.watch(),
            ]);
        }
        if let Some(archive) = self.query.archive
            && self.archive(archive).is_none()
        {
            self.query.archive = None;
            self.clear_filters();
            self.editor = None;
            self.load_fields();
            self.history.clear();
            self.panel = Panel::Main;
        }
        let task = if self.settings_ready && !self.busy && !self.motion.active() {
            self.fetch()
        } else {
            Task::none()
        };
        if self.panel == Panel::Share
            && self
                .share
                .selected
                .is_none_or(|id| self.archive(id).is_none())
        {
            self.share.choose(self.target());
        }
        let reviews = if self.panel == Panel::Reminders {
            self.reminders()
        } else if self.panel == Panel::Review {
            self.reviews(self.review_before)
        } else {
            Task::none()
        };
        Task::batch([task, self.watch(), self.connections(), reviews])
    }

    /// Access reductions invalidate async jobs, accessible labels, cached rows and pairing proofs together.
    fn restrict(&mut self, state: Box<State>) -> Task<Message> {
        let (mut fresh, inspect) = Self::new(std::sync::Arc::clone(&self.path));
        drop(inspect);
        fresh.size = self.size;
        fresh.preferences = self.preferences.display_only();
        fresh.mode = self.mode;
        fresh.startup = self.startup;
        fresh.epoch = self.epoch + 1;
        if self.editor.as_ref().is_some_and(|e| {
            e.dirty
                && state.archives.iter().any(|a| {
                    a.scope.archive == e.key.archive
                        && a.role.allows(sillok_core::policy::Class::Edit)
                })
        }) {
            fresh.editor = self.editor.take();
            fresh.load_fields();
            fresh.unsaved = true;
            fresh.draft_available = true;
        }
        self.access.clear();
        fresh.access = std::mem::take(&mut self.access);
        *self = fresh;
        let load = self.metadata(state);
        self.error = Some("Archive access changed. Reloaded authorized lists.".into());
        Task::batch([load, self.flush()])
    }

    /// A lock clears all rendered data and invalidates outstanding asynchronous completions.
    pub fn locked(&mut self) -> Task<Message> {
        let (mut fresh, task) = Self::new(std::sync::Arc::clone(&self.path));
        fresh.size = self.size;
        fresh.preferences = self.preferences.display_only();
        fresh.mode = self.mode;
        fresh.startup = self.startup;
        fresh.epoch = self.epoch + 1;
        fresh.gate.stage = super::gate::Stage::Unlock;
        fresh.gate.source = fresh.gate.stage;
        self.access.clear();
        fresh.access = std::mem::take(&mut self.access);
        *self = fresh;
        drop(task);
        Task::none()
    }

    /// Arm at most one outstanding event wait per open view.
    pub fn watch(&mut self) -> Task<Message> {
        if self.watching {
            return Task::none();
        }
        let generation = match &self.session {
            Some(value) => value.generation,
            None => return Task::none(),
        };
        self.watching = true;
        self.call(Job::Watch, Request::Wait { generation })
    }

    /// Abandon dangling pins on startup without broadening a query during editing.
    pub fn apply_settings(&mut self, draft: Option<Draft>) -> Task<Message> {
        if let Some(value) = draft {
            match serde_json::from_str::<Preferences>(&value.content) {
                Ok(settings) => {
                    self.query.pane = settings.launch;
                    self.query.archive = settings.archive.filter(|id| self.archive(*id).is_some());
                    self.query.view = settings.pinned.filter(|key| {
                        self.session.as_ref().is_some_and(|state| {
                            state.catalog.views.iter().any(|(archive, _, view)| {
                                *archive == key.archive && view.id == key.item
                            })
                        })
                    });
                    self.selected = settings.selected;
                    self.preferences = settings;
                }
                Err(_) => {
                    self.error = Some("Display settings could not be read. Using defaults.".into())
                }
            }
        }
        self.settings_ready = true;
        self.fetch()
    }

    /// New queries cancel old responses by revision. Local page and report sizes are independent.
    pub fn fetch(&mut self) -> Task<Message> {
        self.revision += 1;
        if self.search.is_some() && self.query.text.starts_with('>') {
            self.loading = false;
            return Task::none();
        }
        self.loading = true;
        self.now = Timestamp::now();
        let days = cache::span(&self.query, self.days);
        if self.cache.leaving(&self.query, days) {
            self.park();
        }
        if let Some(state) = &self.session
            && self
                .cache
                .candidate(&self.query, days, state.generation, self.now)
        {
            return self.call(Job::Stamp(self.revision), Request::Stamp);
        }
        self.read_page()
    }

    /// Transfer the outgoing page without cloning rows, including during the search debounce.
    pub(super) fn park(&mut self) {
        if let Some(page) = self.page.take() {
            self.cache.store(Content::Page(page));
        }
        if let Some(report) = self.report.take()
            && report.next.is_none()
        {
            self.cache.store(Content::Report(report));
        }
    }

    /// Revalidate on demand, including after the helper delivered a change concurrent with navigation.
    pub(super) fn reuse(&mut self, generation: i64) -> Task<Message> {
        if self
            .session
            .as_ref()
            .is_none_or(|s| s.generation != generation)
        {
            self.cache.clear();
            return self.call(Job::Metadata, Request::State);
        }
        self.now = Timestamp::now();
        let days = cache::span(&self.query, self.days);
        match self.cache.take(&self.query, days, generation, self.now) {
            Some(Content::Page(value)) => self.received_page(value),
            Some(Content::Report(value)) => {
                self.report = None;
                self.combine(value)
            }
            None => self.read_page(),
        }
    }

    /// Load one bounded slice from the active local profile.
    fn read_page(&mut self) -> Task<Message> {
        if self.query.pane == Pane::Insights {
            self.report = None;
            self.page = None;
            return self.report_page(None);
        }
        self.report = None;
        self.call(Job::Page(self.revision), Request::Page(self.query.clone()))
    }

    /// Keep the last selection if still present and move focus to its nearest sibling on removal.
    pub fn received_page(&mut self, page: Page) -> Task<Message> {
        self.loading = false;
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

    /// The undo slot is ephemeral. Expiry never deletes the historical event.
    pub fn toast(&mut self, label: &'static str, undo: Option<Request>) -> Task<Message> {
        self.banner = Some(label);
        self.undo = undo.map(Box::new);
        self.toast_revision += 1;
        later(8000, Message::Clear(self.toast_revision))
    }

    /// Normalize the archive selection after adding one locally.
    pub fn select_archive(&mut self, id: Uuid) {
        self.query.archive = Some(id);
        self.organizer = Default::default();
        self.organizer.archive = Some(id);
        self.clear_filters();
        self.cursors.clear();
        self.query.after = None;
    }
}
