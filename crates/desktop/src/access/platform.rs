//! Mount the platform adapter on iced's event thread before showing its native window.
use super::{collect, session::Event};
use accesskit::{ActionHandler, ActionRequest, ActivationHandler, DeactivationHandler, TreeUpdate};
use iced::window;
use std::cell::Cell;
use tokio::sync::mpsc;

#[cfg(target_os = "linux")]
type Adapter = accesskit_unix::Adapter;
#[cfg(windows)]
type Adapter = accesskit_windows::SubclassingAdapter;
#[cfg(target_os = "macos")]
type Adapter = accesskit_macos::SubclassingAdapter;
#[cfg(any(windows, target_os = "macos"))]
use raw_window_handle::RawWindowHandle;

pub struct Native(Adapter);

// The one-shot callback of window::run must return a Send value. Native view objects stay on this thread.
thread_local! {
    static HANDOFF:Cell<Option<Native>>=const {Cell::new(None)};
}

#[derive(Clone)]
pub struct Handler(pub mpsc::Sender<Event>);

impl Handler {
    fn send(&self, event: Event) {
        if matches!(
            self.0.try_send(event),
            Err(mpsc::error::TrySendError::Full(_))
        ) {
            tracing::warn!("Accessibility event queue is full");
        }
    }
}
impl ActivationHandler for Handler {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.send(Event::Active(true));
        Some(collect::empty())
    }
}
impl DeactivationHandler for Handler {
    fn deactivate_accessibility(&mut self) {
        self.send(Event::Active(false));
    }
}
impl ActionHandler for Handler {
    fn do_action(&mut self, request: ActionRequest) {
        if request.target_tree == accesskit::TreeId::ROOT
            && matches!(
                request.action,
                accesskit::Action::Click
                    | accesskit::Action::Focus
                    | accesskit::Action::ScrollIntoView
            )
        {
            self.send(Event::Action(request.target_node, request.action));
        }
    }
}

impl Native {
    /// Called exclusively inside window::run on the owner thread. No borrowed handle escapes.
    pub fn mount(_window: &dyn window::Window, events: Handler) {
        #[cfg(target_os = "linux")]
        let adapter = Adapter::new(events.clone(), events.clone(), events);

        #[cfg(windows)]
        let adapter = match _window.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(handle)) => Adapter::new(
                accesskit_windows::HWND(handle.hwnd.get() as *mut _),
                events.clone(),
                events,
            ),
            _ => return,
        };

        #[cfg(target_os = "macos")]
        let adapter = match _window.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::AppKit(handle)) => {
                // SAFETY: iced passes a live NSView on its owner thread. The adapter retains it and is dropped on this thread.
                unsafe { Adapter::new(handle.ns_view.as_ptr(), events.clone(), events) }
            }
            _ => return,
        };
        HANDOFF.set(Some(Self(adapter)));
    }
    pub fn take() -> Option<Self> {
        HANDOFF.take()
    }

    /// Root coordinates are set explicitly for AT-SPI. AppKit and UI Automation obtain these from the owner.
    pub fn bounds(&mut self, _origin: iced::Point, _size: iced::Size, _scale: f32) {
        #[cfg(target_os = "linux")]
        {
            let outer = collect::rect(iced::Rectangle::new(_origin, _size), _scale);
            self.0.set_root_window_bounds(outer, outer);
        }
    }

    pub fn focus(&mut self, _focused: bool) {
        #[cfg(target_os = "linux")]
        self.0.update_window_focus_state(_focused);
        #[cfg(target_os = "macos")]
        if let Some(events) = self.0.update_view_focus_state(_focused) {
            events.raise();
        }
    }

    pub fn publish(&mut self, tree: TreeUpdate) {
        #[cfg(target_os = "linux")]
        self.0.update_if_active(|| tree);
        #[cfg(any(windows, target_os = "macos"))]
        if let Some(events) = self.0.update_if_active(|| tree) {
            events.raise();
        }
    }
}
