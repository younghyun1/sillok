//! On-device preferences and one-tap reminder actions.
use super::{
    events::{Message, Panel, Setting, Zoom},
    jobs::{Job, Write},
    model::App,
    motion::Motion,
    preferences::Section,
};
use iced::{Size, Task, window};
use sillok::local::api::Request;

impl App {
    /// Discard a stale response after dismissing an older reminder.
    pub(super) fn reminders(&mut self) -> Task<Message> {
        self.review_revision = self.review_revision.wrapping_add(1);
        self.call(Job::Reminders(self.review_revision), Request::Reminders)
    }

    /// A program zoom changes Iced's logical viewport without a window resize event.
    /// Window actions take application points. Iced applies both application and display scaling.
    pub(super) fn rescale(&mut self, before: f32, task: Task<Message>) -> Task<Message> {
        let scale = self.preferences.scale();
        if before == scale {
            return task;
        }
        self.size = Size::new(
            self.size.width * before / scale,
            self.size.height * before / scale,
        );
        let minimum = Size::new(356., (440. / scale).max(280.));
        let needed = Size::new(
            self.size.width.max(minimum.width),
            self.size.height.max(minimum.height),
        );
        let grow = needed != self.size;
        Task::batch([
            task,
            window::oldest().and_then(move |id| {
                let limits = window::set_min_size(id, Some(minimum));
                if grow {
                    limits.chain(window::resize(id, needed))
                } else {
                    limits
                }
            }),
        ])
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
            Setting::Scale(zoom) => {
                let level = match zoom {
                    Zoom::In => prefs.large.saturating_add(1),
                    Zoom::Out => prefs.large.saturating_sub(1),
                    Zoom::Level(level) => level,
                }
                .min(3);
                if prefs.large == level {
                    return Task::none();
                }
                prefs.large = level;
            }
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
            Setting::Section(Section::Account) => return self.panel(Panel::Share),
            Setting::Section(section) => {
                self.settings_section = section;
                let scroll = iced::widget::operation::scroll_to(
                    "settings-body",
                    iced::widget::scrollable::AbsoluteOffset { x: 0., y: 0. },
                );
                if self.panel == Panel::Settings {
                    return scroll;
                }
                return Task::batch([self.panel(Panel::Settings), scroll]);
            }
        }
        self.persist_preferences()
    }
}
