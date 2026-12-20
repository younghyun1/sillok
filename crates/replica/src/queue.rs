//! One bounded command queue and a coalescing wake-up channel per unlocked profile.

use crate::error::Error;
use sillok::local::{api::Reply, network::Control};
use tokio::sync::{mpsc, watch};

pub(crate) struct Message {
    pub command: Control,
    pub complete: Box<dyn FnOnce(Reply) + Send>,
}

#[derive(Copy, Clone, Debug, Default)]
pub(crate) struct Wake {
    pub dirty: u64,
    pub urgent: u64,
    pub resume: u64,
}

#[derive(Clone)]
pub struct Sender {
    commands: mpsc::Sender<Message>,
    wake: watch::Sender<Wake>,
}

pub struct Receiver {
    pub(crate) commands: mpsc::Receiver<Message>,
    pub(crate) wake: watch::Receiver<Wake>,
}

/// Credentials are loaded on the worker after startup. No task reads are needed to park the worker.
pub fn channel() -> (Sender, Receiver) {
    let (commands, rx) = mpsc::channel(8);
    let (wake, events) = watch::channel(Wake::default());
    (
        Sender { commands, wake },
        Receiver {
            commands: rx,
            wake: events,
        },
    )
}

impl Sender {
    /// Never block reminders behind login or a slow remote endpoint.
    pub fn submit(&self, command: Control, complete: impl FnOnce(Reply) + Send + 'static) {
        let message = Message {
            command,
            complete: Box::new(complete),
        };
        if let Err(error) = self.commands.try_send(message) {
            let message = error.into_inner();
            (message.complete)(Error::Busy.reply());
        }
    }

    /// Repeated edits overwrite the notification, while intent remains in the encrypted outbox.
    pub fn dirty(&self, urgent: bool) {
        self.wake.send_modify(|wake| {
            wake.dirty = wake.dirty.wrapping_add(1);
            if urgent {
                wake.urgent = wake.urgent.wrapping_add(1);
            }
        });
    }

    /// Resume or network restoration interrupts transient backoff.
    pub fn resume(&self) {
        self.wake
            .send_modify(|wake| wake.resume = wake.resume.wrapping_add(1));
    }
}
