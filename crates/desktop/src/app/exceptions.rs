//! One-off schedule changes preserve nominal identity.

use super::{events::Message, jobs::Write, model::App};
use iced::Task;
use jiff::Timestamp;
use sillok::local::api::Request;
use sillok_core::task::Change;
use sillok_forms::mutations::change;

impl App {
    /// Moving one future slot is a new schedule revision preserving all other exceptions.
    pub fn move_once(&mut self) -> Task<Message> {
        let Some(form) = &self.editor else {
            return Task::none();
        };
        let key = form.key;
        let Some(old) = form.prior.as_ref() else {
            return Task::none();
        };
        let Some(plan) = old.plan.as_ref() else {
            return Task::none();
        };
        if form.schedule.changed {
            return self.fail("Save cadence changes before moving a single time.");
        }
        let now = Timestamp::now();
        let slot = match self.card(key).and_then(|c| c.next) {
            Some(v) if v.slot.when > now && Some(v.key.revision) == old.revision => v,
            _ => return self.fail("Select a future occurrence of the current schedule."),
        };
        let date: jiff::civil::DateTime = match form.move_time.trim().parse() {
            Ok(value) => value,
            Err(_) => return self.fail("Enter a local date and time such as 2027-01-18 10:30."),
        };
        let zone = match jiff::tz::TimeZone::get(&plan.rule.zone) {
            Ok(z) => z,
            Err(_) => return self.fail("Choose a valid schedule zone."),
        };
        if !matches!(sillok_core::schedule::clock::resolve(&zone,date),Ok((when,_)) if when>now) {
            return self.fail("Choose a future time in the schedule zone.");
        }
        let mut update = plan.clone();
        update.from = now;
        let original = slot.slot.nominal;
        update
            .rule
            .exceptions
            .retain(|entry| entry.original != original);
        update
            .rule
            .exceptions
            .push(sillok_core::schedule::rule::Exception {
                original,
                moved_to: Some(date),
            });
        let mutation = change(Change::Schedule {
            base: old.revision,
            item: key.item,
            plan: Some(Box::new(update)),
        });
        self.write(
            Request::Save {
                archive: key.archive,
                mutations: vec![mutation],
            },
            Write {
                key: Some(key),
                ..Write::simple("Occurrence moved")
            },
        )
    }
}
