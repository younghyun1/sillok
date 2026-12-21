//! Shortcuts are globally available without consuming IME events inside an editor.

use super::{
    events::{Message, Panel, Setting, Ui, Zoom},
    model::App,
};
use iced::{
    Event, Subscription,
    event::{self, Status},
    futures::{Stream, stream},
    keyboard::{self, Key, key::Named},
    window,
};
use jiff::Timestamp;
use sillok_core::schedule::clock::resolve;
use sillok_forms::edit::Creation;
use std::time::Duration;

impl App {
    /// Only animate on demand. A wall timer covers midnight and the next visible time.
    pub fn subscriptions(&self) -> Subscription<Message> {
        let mut sources = vec![
            event::listen_with(keypress),
            window::resize_events().map(|(_, size)| Message::Resize(size)),
            window::close_requests().map(Message::Closing),
            iced::system::theme_changes().map(Message::Theme),
        ];
        #[cfg(feature = "probe")]
        if self.ready_for_probe() {
            sources.push(
                window::frames()
                    .with(self.revision)
                    .map(|(revision, _)| Message::Presented(revision)),
            );
        }
        if self.access.active() {
            sources.push(event::listen_with(|event, _, _| {
                if matches!(
                    event,
                    Event::Mouse(
                        iced::mouse::Event::ButtonReleased(_)
                            | iced::mouse::Event::WheelScrolled { .. }
                    ) | Event::Touch(iced::touch::Event::FingerLifted { .. })
                ) {
                    Some(Message::Access(crate::access::session::Event::Changed))
                } else {
                    None
                }
            }));
        }
        if self.motion.active() {
            sources.push(window::frames().map(Message::Frame));
        }
        if self.session.is_some() {
            let mut wake = match self.today().tomorrow() {
                Ok(date) => match resolve(&self.zone, date.at(0, 0, 0, 0)) {
                    Ok((at, _)) => at.as_millisecond(),
                    Err(_) => i64::MAX,
                },
                Err(_) => i64::MAX,
            };
            for deadline in [
                self.page.as_ref().and_then(|p| p.refresh_ms),
                self.report.as_ref().and_then(|r| r.refresh_ms),
            ]
            .into_iter()
            .flatten()
            {
                if deadline > self.now.as_millisecond() {
                    wake = wake.min(deadline);
                }
            }
            if wake != i64::MAX {
                sources.push(Subscription::run_with((self.epoch, wake), timer));
            }
        }
        Subscription::batch(sources)
    }
}

/// Replacing the deadline drops the previous timer before arming another one.
fn timer(input: &(u64, i64)) -> impl Stream<Item = Message> + use<> {
    let (epoch, at) = *input;
    stream::once(async move {
        let delay = at.saturating_sub(Timestamp::now().as_millisecond()).max(1);
        tokio::time::sleep(Duration::from_millis(delay as u64)).await;
        Message::Clock(epoch)
    })
}

/// Captured text or composition events never become single-key list commands.
fn keypress(event: Event, status: Status, id: window::Id) -> Option<Message> {
    use crate::access::session::Event as Access;
    match event {
        Event::Window(window::Event::Opened { position, .. }) => {
            return Some(Message::Access(Access::Open(id, position)));
        }
        Event::Window(window::Event::Moved(value)) => {
            return Some(Message::Access(Access::Position(value)));
        }
        Event::Window(window::Event::Rescaled(scale)) => {
            return Some(Message::Access(Access::Scale(scale)));
        }
        _ => {}
    }
    if matches!(event, Event::Window(window::Event::Focused)) {
        return Some(Message::Focused);
    }
    if matches!(event, Event::Window(window::Event::Unfocused)) {
        return Some(Message::Background);
    }
    if let Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) = &event {
        return Some(Message::Shift(modifiers.shift()));
    }
    let Event::Keyboard(keyboard::Event::KeyPressed {
        key,
        modifiers,
        repeat,
        ..
    }) = event
    else {
        return None;
    };
    let command = modifiers.command();
    let action = match key.as_ref() {
        Key::Named(Named::Tab) if status == Status::Ignored => {
            return Some(Message::Tab(modifiers.shift()));
        }
        Key::Named(Named::Escape) => Ui::Back,
        Key::Named(Named::Enter) if command && !repeat => Ui::Save,
        Key::Character("z")
            if command
                && !modifiers.shift()
                && !modifiers.alt()
                && !repeat
                && status == Status::Ignored =>
        {
            return Some(Message::UndoShortcut);
        }
        Key::Character("=" | "+") if command && !modifiers.alt() => {
            Ui::Setting(Setting::Scale(Zoom::In))
        }
        Key::Character("-") if command && !modifiers.alt() => {
            Ui::Setting(Setting::Scale(Zoom::Out))
        }
        Key::Character("0") if command && !modifiers.alt() => {
            Ui::Setting(Setting::Scale(Zoom::Level(0)))
        }
        Key::Character("k") if command => Ui::ToggleSearch(true),
        Key::Character("f") if command => Ui::ToggleSearch(false),
        Key::Character("n" | "N") if command && modifiers.shift() && !repeat => {
            Ui::New(Creation::Chore)
        }
        Key::Character("n") if command && !repeat => Ui::New(Creation::Task),
        Key::Character("l") if command => Ui::Panel(Panel::ConfirmLock),
        Key::Character(",") if command => Ui::Panel(Panel::Settings),
        _ if status == Status::Captured || command => return None,
        Key::Named(Named::PageUp) if !repeat && modifiers.is_empty() => Ui::Previous,
        Key::Named(Named::PageDown) if !repeat && modifiers.is_empty() => Ui::Next,
        Key::Named(Named::ArrowLeft) => Ui::Outline(super::outline::Action::Walk(false)),
        Key::Named(Named::ArrowRight) => Ui::Outline(super::outline::Action::Walk(true)),
        Key::Named(Named::ArrowUp) => Ui::Focus(-1),
        Key::Named(Named::ArrowDown) => Ui::Focus(1),
        Key::Named(Named::Enter) if !repeat => Ui::OpenFocused,
        Key::Named(Named::Space) if !repeat => Ui::FinishFocused,
        _ => return None,
    };
    Some(Message::Ui(action))
}
