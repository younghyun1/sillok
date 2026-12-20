//! One bounded event stream per native window. Coalesce layout changes while a traversal is in flight.
use super::{
    activate::Activate,
    collect::{self, Collect},
    platform::{Handler, Native},
    reveal::Reveal,
};
use crate::app::{
    events::{Message, Ui},
    model::App,
};
use accesskit::{Action, NodeId, TreeUpdate};
use iced::{Point, Task, advanced::widget::operate, futures::stream, window};
use tokio::sync::mpsc;

pub enum Event {
    Open(window::Id, Option<Point>),
    Attached(window::Id),
    Position(Point),
    DisplayOrigin(Option<Point>),
    Scale(f32),
    Active(bool),
    Action(NodeId, Action),
    Invoke(u64, Option<Ui>),
    Publish(u64, Box<TreeUpdate>),
    Changed,
}

#[derive(Default)]
pub struct Session {
    native: Option<Native>,
    origin: Point,
    scale: f32,
    active: bool,
    focused: bool,
    reading: bool,
    dirty: bool,
}

impl Session {
    /// Drop every old accessible label immediately on lock or withdrawal, before any pending redraw.
    pub fn clear(&mut self) {
        if let Some(native) = self.native.as_mut()
            && self.active
        {
            native.publish(collect::empty())
        }
        self.dirty = false;
        self.reading = false;
    }

    pub fn active(&self) -> bool {
        self.active
    }

    /// Preserve keyboard focus as events arrive during attachment.
    pub fn focus(&mut self, focused: bool) {
        self.focused = focused;
        if let Some(native) = self.native.as_mut() {
            native.focus(focused);
        }
    }

    fn mount(&mut self, id: window::Id, origin: Option<Point>) -> Task<Message> {
        if let Some(point) = origin {
            self.origin = point
        }
        self.scale = 1.;
        let (send, receive) = mpsc::channel(64);
        let incoming = stream::unfold(receive, |mut events| async move {
            events.recv().await.map(|event| (event, events))
        });
        Task::batch([
            Task::run(incoming, Message::Access),
            window::run(id, move |window| {
                Native::mount(window, Handler(send));
                Message::Access(Event::Attached(id))
            }),
            window::scale_factor(id).map(|v| Message::Access(Event::Scale(v))),
        ])
    }
}

/// The second tree walk happens only for keyboard navigation or an external focus action.
pub fn reveal() -> Task<Message> {
    operate(Reveal::default()).map(|()| Message::Access(Event::Changed))
}

impl App {
    /// No timer, accessibility query or shadow archive while assistive technology is inactive.
    pub fn describe(&mut self) -> Task<Message> {
        if !self.access.active || self.access.native.is_none() {
            return Task::none();
        }
        if self.access.reading {
            self.access.dirty = true;
            return Task::none();
        }
        let scale = self.access.scale * self.preferences.scale();
        if let Some(native) = self.access.native.as_mut() {
            native.bounds(collect::window_bounds(
                self.access.origin,
                self.size,
                self.access.scale,
                self.preferences.scale(),
            ));
        }
        let epoch = self.epoch;
        self.access.reading = true;
        self.access.dirty = false;
        let announcement = self.error.as_deref().or(self.banner);
        operate(Collect::new(
            self.size,
            scale,
            announcement,
            self.zone.clone(),
            self.preferences.clock12,
        ))
        .map(move |tree| Message::Access(Event::Publish(epoch, Box::new(tree))))
    }

    pub fn assist(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::Open(id, origin) => return self.access.mount(id, origin),
            Event::Attached(id) => {
                self.access.native = Native::take();
                if self.access.native.is_none() {
                    tracing::warn!("No native accessibility adapter")
                }
                self.access.focus(self.access.focused);
                return Task::batch([
                    self.describe(),
                    window::set_mode(id, window::Mode::Windowed),
                ]);
            }
            Event::Active(value) => {
                self.access.active = value;
                if value {
                    // The window may have moved while no assistive technology was connected.
                    let location = window::oldest()
                        .and_then(window::position)
                        .map(|point| Message::Access(Event::DisplayOrigin(point)));
                    return Task::batch([location, self.describe()]);
                }
            }
            Event::DisplayOrigin(Some(origin)) => self.access.origin = origin,
            Event::Position(p) => {
                // Iced's Moved event includes app zoom. Store positions in display points.
                let zoom = self.preferences.scale();
                self.access.origin = Point::new(p.x * zoom, p.y * zoom);
            }
            Event::Scale(s) => self.access.scale = s,
            Event::Action(id, action) if self.access.active => {
                let epoch = self.epoch;
                return operate(Activate::new(id, action))
                    .map(move |command| Message::Access(Event::Invoke(epoch, command)));
            }
            Event::Invoke(epoch, command) if epoch == self.epoch && self.access.active => {
                return match command {
                    Some(ui) => self.update(Message::Ui(ui)),
                    None => reveal(),
                };
            }
            Event::Publish(epoch, tree) if epoch == self.epoch => {
                self.access.reading = false;
                if !self.access.dirty {
                    if self.access.active
                        && let Some(native) = self.access.native.as_mut()
                    {
                        native.publish(*tree)
                    }
                    return Task::none();
                }
            }
            Event::Changed => {}
            _ => return Task::none(),
        }
        self.describe()
    }
}
