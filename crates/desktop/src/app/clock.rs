//! Keep date-sensitive reads on the current civil day after sleep or a zone change.
use super::{events::Message, jobs::Job, model::App};
use iced::Task;
use jiff::Timestamp;
use sillok::local::api::Request;

impl App {
    /// Re-read the named system zone on focus or a scheduled wake. The vault remains unchanged.
    pub(super) fn update_clock(&mut self, tick: bool) -> Task<Message> {
        let zone = jiff::tz::TimeZone::system();
        let now = Timestamp::now();
        let today = self.today();
        let changed = self.zone != zone || today != zone.to_datetime(now).date();
        if !changed && !tick {
            return self.call(Job::Metadata, Request::State);
        }
        if changed {
            self.first_page();
            self.cache.clear();
        }
        if let Some(name) = zone.iana_name() {
            self.query.zone = name.to_owned();
            self.zone = zone;
        }
        self.now = now;
        if today == self.query.date {
            self.query.date = self.today();
        }
        if self.report_end == Some(today) {
            self.report_end = Some(self.today());
        }
        self.fetch()
    }
}
