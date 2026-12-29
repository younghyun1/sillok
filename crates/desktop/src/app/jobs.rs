//! Background work is tagged with the active session and view revision.

use super::gate::Gate;
use super::{events::Message, model::App};
use iced::Task;
use sillok::{
    local::api::{Reply, Request},
    vault::inspection::Inspection,
};
use sillok_core::client::Ref;
use std::time::Duration;

/// Track what a response is allowed to change.
pub enum Job {
    Connections(u64),
    Peers(u64, uuid::Uuid),
    Network,
    Inspect,
    Unlock,
    Watch,
    Visible,
    Metadata,
    Stamp(u64),
    Page(u64),
    Parents(u64),
    Report(u64),
    Settings,
    RestoreDraft,
    RestoreItem(Ref),
    InspectItem(Ref),
    History(super::history::Read),
    Reconcile(Ref),
    Reminders(u64),
    Reviews(u64),
    Log(u64),
    Diagnostics,
    Security,
    Snooze(uuid::Uuid),
    Write(Box<Write>),
    Persist(u64),
    Preferences,
    Lock,
}

/// Undo operations preserve immutable event identifiers.
pub struct Write {
    pub key: Option<Ref>,
    pub label: &'static str,
    pub undo: Option<Request>,
    pub close: bool,
    pub animate: bool,
}

impl Write {
    /// Successful operations can carry an eight-second undo command.
    pub fn simple(label: &'static str) -> Self {
        Self {
            key: None,
            label,
            undo: None,
            close: false,
            animate: false,
        }
    }
}

/// Gate inspection may resume a saved device session.
pub enum Payload {
    Account,
    Found(Inspection, super::gate::Saved),
    File(&'static str),
    Reply(Box<Reply>),
}

/// Typed work takes ownership of passwords and edit buffers while off the UI thread.
pub enum Work {
    Account(String),
    Inspect(bool),
    Unlock(Box<Gate>, bool),
    Call(Box<Request>),
}

impl App {
    /// Small reads use the bounded I/O pool.
    pub fn call(&self, job: Job, request: Request) -> Task<Message> {
        self.run(job, Work::Call(Box::new(request)))
    }

    /// Only one mutation is in flight. The next operation must observe the new row versions.
    pub fn write(&mut self, request: Request, write: Write) -> Task<Message> {
        if self.busy {
            return Task::none();
        }
        self.busy = true;
        self.error = None;
        self.call(Job::Write(Box::new(write)), request)
    }
}

/// Debounced jobs expire if a newer generation already ran.
pub fn later(ms: u64, message: Message) -> Task<Message> {
    Task::perform(
        async move {
            tokio::time::sleep(Duration::from_millis(ms)).await;
            message
        },
        std::convert::identity,
    )
}
