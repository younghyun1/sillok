//! Queue ownership makes shutdown a channel disconnect, even when the queue is full.

use crate::{Error, Role, health::Health, record::Record, sink::Sink, writer};
use crossbeam_channel::{Receiver, Sender, bounded};
use std::{
    sync::{Arc, Weak, atomic::Ordering},
    thread::{Builder, JoinHandle},
    time::Duration,
};
use tracing::{Event, Subscriber};
use tracing_subscriber::{layer::Context, registry::LookupSpan};

type Packet = Box<Record>;

/// The subscriber holds only a weak sender. In-flight producers finish before disconnect.
pub(crate) struct Queue {
    free: Receiver<Packet>,
    recycle: Sender<Packet>,
    active: Weak<Sender<Packet>>,
    reserve: usize,
}

/// The last strong reference outside an event belongs to the application's entry point.
pub(crate) struct Driver {
    active: Arc<Sender<Packet>>,
    done: Receiver<()>,
    thread: JoinHandle<()>,
}

impl Driver {
    /// A broken pipe must never hold up vault sealing or process shutdown indefinitely.
    pub(crate) fn stop(self, limit: Duration) -> Result<(), Error> {
        drop(self.active);
        match self.done.recv_timeout(limit) {
            Ok(()) => match self.thread.join() {
                Ok(()) => Ok(()),
                Err(_) => Err(Error::Stopped),
            },
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => Err(Error::Timeout),
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => Err(Error::Stopped),
        }
    }
}

impl Queue {
    /// Preallocate both the bounded channels and the reusable packet pool.
    pub(crate) fn open(
        role: Role,
        sink: impl Sink,
        health: Arc<Health>,
    ) -> Result<(Self, Driver), Error> {
        let capacity = health.capacity;
        let (recycle, free) = bounded(capacity);
        let (send, input) = bounded(capacity);
        let (finished, done) = bounded(1);
        for _ in 0..capacity {
            if recycle.try_send(Box::new(Record::new(role))).is_err() {
                return Err(Error::Stopped);
            }
        }
        let active = Arc::new(send);
        let queue = Self {
            active: Arc::downgrade(&active),
            recycle: recycle.clone(),
            free,
            reserve: capacity / 8,
        };
        let worker = move || {
            writer::run(sink, role, &health, input, recycle);
            // Disconnection means the caller already waited for the bounded drain interval.
            match finished.send(()) {
                Ok(()) | Err(_) => {}
            }
        };
        let thread = match Builder::new()
            .name("sillok-log".into())
            .stack_size(512 * 1024)
            .spawn(worker)
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok((
            queue,
            Driver {
                active,
                done,
                thread,
            },
        ))
    }

    /// The producer never waits for a slot or performs a write. Reserve headroom for warnings.
    pub(crate) fn enqueue<S>(&self, health: &Health, event: &Event<'_>, ctx: Context<'_, S>)
    where
        S: Subscriber + for<'a> LookupSpan<'a>,
    {
        let sender = match self.active.upgrade() {
            Some(value) => value,
            None => return,
        };
        if *event.metadata().level() > tracing::Level::WARN && self.free.len() <= self.reserve {
            health.dropped_full.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let mut slot = match self.free.try_recv() {
            Ok(value) => value,
            Err(_) => {
                health.dropped_full.fetch_add(1, Ordering::Relaxed);
                return;
            }
        };
        let generation = health.generation.load(Ordering::Acquire);
        if !slot.capture(event, ctx, generation) {
            health.dropped_size.fetch_add(1, Ordering::Relaxed);
            self.recycle(slot);
            return;
        }
        match sender.try_send(slot) {
            Ok(()) => {
                health.accepted.fetch_add(1, Ordering::Relaxed);
            }
            Err(error) => {
                health.failed.fetch_add(1, Ordering::Relaxed);
                self.recycle(error.into_inner());
            }
        }
    }

    /// A producer still owns a slot, so returning it cannot exceed the fixed pool size.
    fn recycle(&self, packet: Packet) {
        if let Err(error) = self.recycle.try_send(packet) {
            drop(error);
        }
    }
}
