//! On-device preferences and one-tap reminder actions.
use super::{
    events::{Message, Panel, Setting},
    jobs::{Job, Write},
    model::App,
    motion::Motion,
};
use iced::Task;
use sillok::local::api::Request;

impl App {
    /// Discard a stale response after dismissing an older reminder.
    pub(super) fn reminders(&mut self) -> Task<Message> {
        self.review_revision = self.review_revision.wrapping_add(1);
        self.call(Job::Reminders(self.review_revision), Request::Reminders)
    }

    /// Profile preferences never change an occurrence or another device's notification policy.
    pub(super) fn setting(&mut self, setting: Setting) -> Task<Message> {
        let prefs = &mut self.preferences;
        match setting {
            Setting::Compact => prefs.compact = !prefs.compact,
            Setting::Motion => {
                prefs.reduce_motion = !prefs.reduce_motion;
                self.motion = Motion::idle();
            }
            Setting::Scale => prefs.large = (prefs.large + 1) % 4,
            Setting::Clock => prefs.clock12 = !prefs.clock12,
            Setting::Sunday => prefs.sunday = !prefs.sunday,
            Setting::Rtl => prefs.rtl = !prefs.rtl,
            Setting::Pin => {
                prefs.launch = self.query.pane;
                prefs.archive = self.query.archive;
                prefs.pinned = self.query.view;
            }
            Setting::Log => {
                self.log_revision = self.log_revision.wrapping_add(1);
                return self.call(Job::Log(self.log_revision), Request::Log);
            }
            Setting::ClearDiagnostics => {
                self.log_revision = self.log_revision.wrapping_add(1);
                self.log.clear();
                return self.write(
                    Request::ClearDiagnostics,
                    Write::simple("Diagnostics cleared"),
                );
            }
            Setting::Test => {
                return self.write(Request::TestAlert, Write::simple("Test requested"));
            }
            Setting::Mute => {
                return self.write(
                    Request::ToggleMute,
                    Write::simple("Device reminders updated"),
                );
            }
            Setting::Forget => {
                return self.write(Request::ForgetDevice, Write::simple("Device key removed"));
            }
            Setting::Startup => return self.startup(true),
            Setting::Login => return self.panel(Panel::Share),
        }
        self.persist_preferences()
    }
}
