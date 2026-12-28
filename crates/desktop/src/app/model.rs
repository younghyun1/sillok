//! The window owns one viewport, one inspector and one optional range report.

use super::{
    bootstrap,
    catalog::Organizer,
    events::{Message, Panel},
    gate::Gate,
    jobs::{Job, Work},
    motion::Motion,
    preferences::{Preferences, Section},
};
use iced::{Size, Task, theme::Mode, widget::image::Handle};
use jiff::{
    Timestamp,
    civil::{Date, Time},
    tz::TimeZone,
};
use sillok::{
    local::api::{Request, State},
    vault::archive::Archive,
};
use sillok_core::client::{Card, Page, Query, Ref, Report};
use sillok_forms::edit::Editor;
use std::{collections::BTreeSet, path::Path, sync::Arc};
use uuid::Uuid;

/// All counters advance independently to suppress late replies and superseded drafts.
pub struct App {
    pub access: crate::access::session::Session,
    #[cfg(feature = "probe")]
    pub probe: Option<super::probe::Run>,
    pub path: Arc<Path>,
    pub startup: crate::login::startup::Startup,
    pub mark: Option<Handle>,
    pub size: Size,
    pub mode: Mode,
    pub preferences: Preferences,
    pub settings_section: Section,
    pub epoch: u64,
    pub revision: u64,
    pub search_revision: u64,
    pub draft_revision: u64,
    pub toast_revision: u64,
    pub session: Option<Box<State>>,
    pub gate: Gate,
    pub now: Timestamp,
    pub zone: TimeZone,
    pub query: Query,
    pub cache: super::cache::Cache,
    pub page: Option<Page>,
    pub cursors: super::paging::Trail,
    pub page_input: String,
    pub turning: bool,
    pub rail: usize,
    pub earlier: bool,
    pub offset: f32,
    pub report: Option<Report>,
    pub report_end: Option<Date>,
    pub days: u16,
    pub table: bool,
    pub months: bool,
    pub chore_index: usize,
    pub more_schedules: bool,
    pub loading: bool,
    pub busy: bool,
    pub panel: Panel,
    pub selected: Option<Ref>,
    pub bulk: BTreeSet<Ref>,
    pub bulk_date: String,
    pub shift: bool,
    pub search: Option<Box<super::search::Origin>>,
    pub delay: Option<Box<super::snooze::Choice>>,
    pub anchor: Option<super::search::Anchor>,
    pub explain: bool,
    pub editor: Option<Box<Editor>>,
    pub calendar: Option<super::dates::Calendar>,
    pub parents: super::parents::Picker,
    pub body: iced::widget::text_editor::Content,
    pub history: super::history::History,
    pub reminders: Option<Vec<sillok::vault::foreground::Prompt>>,
    pub reviews: Vec<sillok::vault::review::Review>,
    pub review_before: Option<i64>,
    pub review_revision: u64,
    pub organizer: Organizer,
    pub share: super::sharing::Share,
    pub link_revision: u64,
    pub connecting: bool,
    pub motion: Motion,
    pub error: Option<String>,
    pub banner: Option<&'static str>,
    pub undo: Option<Box<Request>>,
    pub muted: bool,
    pub security: Vec<String>,
    pub log_revision: u64,
    pub log: Vec<String>,
    pub issues: Vec<String>,
    pub watching: bool,
    pub persisting: bool,
    pub unsaved: bool,
    pub closing: Option<iced::window::Id>,
    pub lock_after_save: bool,
    pub prefs_dirty: bool,
    pub prefs_writing: bool,
    pub draft_available: bool,
    pub settings_ready: bool,
}

impl App {
    /// No synchronous inspection, keychain prompt, network or SQL on the first frame.
    pub fn new(path: Arc<Path>) -> (Self, Task<Message>) {
        let now = Timestamp::now();
        let zone = TimeZone::system();
        let name = match zone.iana_name() {
            Some(value) => value,
            None => "UTC",
        };
        let query = Query::today(zone.to_datetime(now).date(), name.into());
        let mark = bootstrap::mark(include_bytes!("../../../../assets/brand/sillok-128.png"))
            .map(|image| Handle::from_rgba(128, 128, image.into_raw()));
        let mut app = Self {
            access: Default::default(),
            #[cfg(feature = "probe")]
            probe: super::probe::Run::load(),
            startup: Default::default(),
            path,
            mark,
            size: Size::new(1232., 782.),
            mode: Mode::None,
            preferences: Preferences::default(),
            settings_section: Section::default(),
            epoch: 1,
            revision: 0,
            search_revision: 0,
            draft_revision: 0,
            toast_revision: 0,
            session: None,
            gate: Gate::default(),
            now,
            zone,
            query,
            cache: Default::default(),
            page: None,
            cursors: Default::default(),
            page_input: String::new(),
            turning: false,
            rail: 0,
            earlier: false,
            offset: 0.,
            report: None,
            report_end: None,
            days: 91,
            table: false,
            months: true,
            chore_index: 0,
            more_schedules: false,
            loading: false,
            busy: false,
            panel: Panel::Main,
            selected: None,
            bulk: BTreeSet::new(),
            bulk_date: String::new(),
            shift: false,
            search: None,
            delay: None,
            anchor: None,
            explain: false,
            editor: None,
            calendar: None,
            parents: Default::default(),
            body: iced::widget::text_editor::Content::new(),
            history: Default::default(),
            reminders: None,
            reviews: Vec::new(),
            review_before: None,
            review_revision: 0,
            organizer: Organizer::default(),
            share: Default::default(),
            link_revision: 0,
            connecting: false,
            motion: Motion::idle(),
            error: None,
            banner: None,
            undo: None,
            muted: false,
            security: Vec::new(),
            log: Vec::new(),
            log_revision: 0,
            issues: Vec::new(),
            watching: false,
            persisting: false,
            unsaved: false,
            closing: None,
            lock_after_save: false,
            prefs_dirty: false,
            prefs_writing: false,
            draft_available: false,
            settings_ready: false,
        };
        let login = app.startup(false);
        let task = app.run(Job::Inspect, Work::Inspect(true));
        (
            app,
            Task::batch([task, login, iced::system::theme().map(Message::Theme)]),
        )
    }

    /// All presentation dates are resolved from the same frame time.
    pub fn today(&self) -> Date {
        self.zone.to_datetime(self.now).date()
    }

    /// Suggest a future local time on a ten-minute boundary.
    pub fn start_time(&self) -> Time {
        let time = self.zone.to_datetime(self.now).time();
        let mins = (i16::from(time.hour()) * 60 + i16::from(time.minute())) / 10 * 10 + 10;
        match Time::new(((mins / 60) % 24) as i8, (mins % 60) as i8, 0, 0) {
            Ok(value) => value,
            Err(_) => Time::MIN,
        }
    }

    /// An archive must still be visible to be selectable.
    pub fn archive(&self, id: Uuid) -> Option<&Archive> {
        self.session
            .as_ref()
            .and_then(|s| s.archives.iter().find(|a| a.scope.archive == id))
    }

    /// Personal is the default target for the united view.
    pub fn target(&self) -> Uuid {
        match self.query.archive {
            Some(value) => value,
            None => match &self.session {
                Some(s) => s.personal,
                None => Uuid::nil(),
            },
        }
    }

    /// Look up by identity instead of retaining indices across a page refresh.
    pub fn card(&self, key: Ref) -> Option<&Card> {
        self.page
            .as_ref()
            .and_then(|page| page.items.iter().find(|row| row.key == key))
    }

    /// A stable height supports row arithmetic and keyboard paging.
    pub fn row_height(&self) -> f32 {
        self.height_for(self.page.as_ref())
    }

    /// An explicit saved layout takes precedence over the normal profile density.
    pub fn height_for(&self, page: Option<&Page>) -> f32 {
        let compact = match page.and_then(|p| p.compact) {
            Some(v) => v,
            None => self.preferences.compact,
        };
        if self.preferences.scale() >= 1.5 || (self.size.width < 430. && !compact) {
            54.
        } else if compact {
            32.
        } else {
            40.
        }
    }

    /// Keep actionable feedback until the user retries or dismisses it.
    pub fn fail(&mut self, error: impl Into<String>) -> Task<Message> {
        self.error = Some(error.into());
        Task::none()
    }
}
