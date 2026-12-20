//! Snooze an immutable slot. A preview carries no authority to apply a stale change.
use super::{
    events::{Action, Message, Panel},
    jobs::Job,
    model::App,
};
use iced::Task;
use jiff::{Timestamp, civil::DateTime};
use sillok::{local::api::Request, vault::snooze::Bounds};
use sillok_core::{client::Occasion, schedule::clock::resolve};
use uuid::Uuid;

pub struct Choice {
    pub id: Uuid,
    pub at: Occasion,
    pub bounds: Option<Bounds>,
    pub custom: String,
    previous: Panel,
}

impl App {
    /// Never look up a mutable card from an asynchronous response.
    pub(super) fn preview_delay(&mut self, at: Occasion) -> Task<Message> {
        let id = Uuid::now_v7();
        self.delay = Some(Box::new(Choice {
            id,
            at,
            bounds: None,
            custom: String::new(),
            previous: self.panel,
        }));
        self.panel = Panel::Snooze;
        self.call(Job::Snooze(id), Request::Snooze(Box::new(at)))
    }

    pub(super) fn have_delay(&mut self, id: Uuid, bounds: Bounds) {
        let Some(state) = self
            .delay
            .as_mut()
            .filter(|d| self.panel == Panel::Snooze && d.id == id)
        else {
            return;
        };
        state.bounds = Some(bounds);
        if let Ok(at) = bounds.preset(10) {
            state.custom = self
                .zone
                .to_datetime(at)
                .strftime("%Y-%m-%d %H:%M")
                .to_string();
        }
    }

    /// Cancel keeps the original editor and its unsaved changes.
    pub(super) fn return_from_delay(&mut self) {
        self.panel = match self.delay.take() {
            Some(choice) => choice.previous,
            None => Panel::Main,
        };
    }

    pub(super) fn delay_until(&mut self, minutes: Option<u16>) -> Task<Message> {
        let Some(state) = self.delay.as_ref().filter(|_| self.panel == Panel::Snooze) else {
            return Task::none();
        };
        let Some(bounds) = state.bounds else {
            return Task::none();
        };
        let value = match minutes {
            Some(n) => match bounds.preset(n) {
                Ok(value) => value,
                Err(_) => return self.fail("This time has passed."),
            },
            None => {
                let wall = match DateTime::strptime("%Y-%m-%d %H:%M", state.custom.trim()) {
                    Ok(value) => value,
                    Err(_) => return self.fail("Use a local date and time in YYYY-MM-DD HH:MM."),
                };
                match resolve(&self.zone, wall) {
                    Ok((value, false)) => value,
                    _ => {
                        return self
                            .fail("This local time is skipped or repeated. Choose another time.");
                    }
                }
            }
        };
        if !bounds.accepts(value) || value <= Timestamp::now() {
            return self.fail("Choose a future time in the displayed range.");
        }
        let at = state.at;
        self.return_from_delay();
        self.slot(at, Action::Until(value))
    }
}
