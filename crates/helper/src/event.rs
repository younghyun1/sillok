//! The storage owner serializes these bounded messages from local I/O and the native adapters.

use sillok::{
    local::{
        api::{Reply, Request},
        channel::Responder,
    },
    vault::delivery::{Alert, Cancellation},
};
use tokio::sync::{mpsc, watch};
use uuid::Uuid;

/// No raw credentials enter either queue.
pub enum Event {
    Local(Box<Request>, Responder),
    Sync(sillok_replica::store::Job),
    #[cfg(target_os = "macos")]
    Bridge,
    Wake,
    Reconcile,
    Submitted {
        handle: Uuid,
        platform: Option<String>,
    },
    Withdrawn(Uuid),
    #[cfg(unix)]
    Action(Uuid, sillok::vault::delivery::Click),
    Screen(crate::privacy::Source, bool),
    Mute,
    Lock,
    Quit,
    Fault(&'static str),
}

/// Commands issued off the store thread. Every entry is bounded and independent of a connection.
pub enum Platform {
    Send(Alert),
    Cancel(Cancellation),
    State {
        wake: Option<i64>,
        muted: bool,
        service: sillok::vault::replica::status::Service,
    },
    Test,
    Close,
}

pub type Inbox = crossbeam_channel::Sender<Event>;
pub type Replies = crossbeam_channel::Sender<(Responder, Reply)>;

/// Only the latest physical deadline is armed. Revisions allow rearming the same exact deadline.
#[derive(Copy, Clone, PartialEq, Eq)]
pub struct Deadline {
    pub at: Option<i64>,
    pub serial: u64,
}

/// The owner retains output handles, never references to the receiver internals.
pub struct Outputs {
    pub local_relay: bool,
    pub platform: mpsc::Sender<Platform>,
    pub timer: watch::Sender<Deadline>,
    pub replies: Replies,
    pub sync: sillok_replica::queue::Sender,
}
