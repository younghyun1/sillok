//! The vault, roster, leases and decrypted state have one owning thread.

mod delivery;

use super::{
    credentials,
    event::{Deadline, Event, Outputs, Platform},
};
use jiff::Timestamp;
use sillok::{
    error::SillokError as Error,
    local::{
        api::{Reply, Request},
        channel::Responder,
    },
    vault::profile::Vault,
};
use std::collections::{HashSet, VecDeque};
use uuid::Uuid;

pub struct Owner {
    pub vault: Vault,
    pub out: Outputs,
    waiters: Vec<Responder>,
    pending: HashSet<Uuid>,
    muted: bool,
    hidden: bool,
    issues: VecDeque<&'static str>,
    armed: Deadline,
    generation: i64,
    service: sillok::vault::replica::status::Service,
}

impl Owner {
    /// Restore the durable deadline index once. Normal operations refresh only affected rows.
    pub fn new(vault: Vault, out: Outputs) -> Result<Self, Error> {
        let generation = match vault.generation() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut state = Self {
            vault,
            out,
            generation,
            service: Default::default(),
            muted: false,
            hidden: false,
            issues: VecDeque::new(),
            waiters: Vec::new(),
            pending: HashSet::new(),
            armed: Deadline {
                at: None,
                serial: 0,
            },
        };
        match state.rearm() {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match state.flush(true) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(state)
    }

    /// Return a pending lock acknowledgement to be completed after key disposal.
    pub fn run(&mut self, inbound: crossbeam_channel::Receiver<Event>) -> Option<Responder> {
        for event in inbound {
            let local = matches!(event, Event::Local(..) | Event::Action(..));
            let seen = self.generation;
            if matches!(event, Event::Reconcile) {
                self.out.sync.resume();
            }
            let reset = matches!(event, Event::Wake | Event::Reconcile);
            match event {
                Event::Quit => break,
                Event::Sync(job) => {
                    job.run(&mut self.vault);
                    if matches!(self.vault.generation(),Ok(value) if value==seen) {
                        continue;
                    }
                }
                Event::Local(command, responder) => {
                    if matches!(*command, Request::Lock) {
                        return Some(responder);
                    }
                    self.local(*command, responder);
                }
                other => {
                    if let Err(error) = self.native(other) {
                        tracing::warn!(code = error.code(), "Desktop event failed");
                        self.issue("A reminder action could not be saved. Check Today.");
                    }
                }
            }
            if let Err(error) = self.flush(reset) {
                tracing::error!(code = error.code(), "Local reconciliation failed");
                self.issue("Reminder registration is delayed. Check storage and permissions.");
                self.arm(Some(Timestamp::now().as_millisecond() + 30000));
            }
            if local && self.generation != seen {
                match self.vault.pending() {
                    Ok(Some(urgent)) => self.out.sync.dirty(urgent),
                    Ok(None) => {}
                    Err(error) => {
                        tracing::warn!(code = error.code(), "Cannot inspect pending changes")
                    }
                }
            }
        }
        None
    }

    /// A notification action remains available after screen lock. Private content does not.
    fn local(&mut self, request: Request, responder: Responder) {
        let result = match request {
            Request::Wait { generation } if generation == self.generation && !self.hidden => {
                if self.waiters.len() < 16 {
                    self.waiters.push(responder);
                    return;
                }
                Err(Error::Busy("Too many waiting views".into()))
            }
            Request::Click { handle, click } => self
                .vault
                .handle(Request::Click { handle, click }, Timestamp::now()),
            _ if self.hidden => Err(Error::operation(
                "screen_locked",
                "Unlock your desktop to view this profile.",
            )),
            Request::Wait { .. } => Ok(Reply::Changed(self.generation)),
            Request::Network(command) => {
                let replies = self.out.replies.clone();
                self.out.sync.submit(*command, move |reply| {
                    if replies.try_send((responder, reply)).is_err() {
                        tracing::debug!("Network operation recipient closed");
                    }
                });
                return;
            }
            Request::Diagnostics => Ok(Reply::Diagnostics {
                wake: self.armed.at,
                muted: self.muted,
                issues: self.issues.iter().map(|s| s.to_string()).collect(),
            }),
            Request::ToggleMute => match self.toggle() {
                Ok(()) => Ok(Reply::Ok),
                Err(error) => Err(error),
            },
            Request::TestAlert => match self.out.platform.try_send(Platform::Test) {
                Ok(()) => Ok(Reply::Ok),
                Err(_) => Err(Error::Busy("Notification adapter is busy".into())),
            },
            Request::ForgetDevice => match credentials::forget(&self.vault) {
                Ok(()) => Ok(Reply::Ok),
                Err(error) => Err(error),
            },
            request => self.vault.handle(request, Timestamp::now()),
        };
        if self
            .out
            .replies
            .try_send((responder, Reply::result(result)))
            .is_err()
        {
            self.issue("A local reply timed out. Refresh before retrying.");
        }
    }

    /// Never retain arbitrary system error text or task content in diagnostics.
    fn issue(&mut self, issue: &'static str) {
        if self.issues.back() == Some(&issue) {
            return;
        }
        if self.issues.len() >= 32 {
            self.issues.pop_front();
        }
        self.issues.push_back(issue);
    }

    /// Reconcile after startup, resume or clock changes.
    fn rearm(&mut self) -> Result<(), Error> {
        let mut cursor = None;
        let now = Timestamp::now();
        loop {
            let next = match self.vault.rearm(cursor, now) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            cursor = next;
            if cursor.is_none() {
                return Ok(());
            }
        }
    }

    /// Time changes coalesce through one watch channel. No proportional in-memory timer heap.
    fn arm(&mut self, at: Option<i64>) {
        self.armed = Deadline {
            at,
            serial: self.armed.serial.wrapping_add(1),
        };
        self.out.timer.send_replace(self.armed);
        self.platform_status();
    }

    /// Publish the last observed online state without changing any timer.
    fn platform_status(&self) {
        if self
            .out
            .platform
            .try_send(Platform::State {
                wake: self.armed.at,
                muted: self.muted,
                service: self.service,
            })
            .is_err()
        {
            tracing::debug!("Platform status queue full");
        }
    }

    /// Durable local work always precedes notifications and external submission.
    fn flush(&mut self, reset: bool) -> Result<(), Error> {
        let generation = match self.vault.generation() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let previous = self.service;
        if generation != self.generation || reset {
            self.service = match self.vault.service() {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
        }
        if generation != self.generation {
            self.generation = generation;
            self.notify();
        }
        let entries = match self.vault.cancellations() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        for entry in entries {
            let handle = entry.handle;
            if self.pending.contains(&handle) {
                continue;
            }
            if self.out.platform.try_send(Platform::Cancel(entry)).is_err() {
                break;
            }
            self.pending.insert(handle);
        }
        let wake = if self.muted {
            None
        } else {
            let value = match self.vault.wake_at() {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            value
        };
        if reset || wake != self.armed.at {
            self.arm(wake);
        } else if previous != self.service {
            self.platform_status();
        }
        Ok(())
    }

    /// Schedule removal of registered banners before withdrawing the endpoint.
    pub fn stop(&mut self) {
        self.hidden = true;
        self.muted = true;
        self.notify();
        if let Err(error) = self.vault.cancel_all() {
            tracing::warn!(code = error.code(), "Cannot cancel pending reminders");
        }
        if let Err(error) = self.flush(true) {
            tracing::warn!(code = error.code(), "Cannot withdraw stale requests");
        }
        if self.out.platform.blocking_send(Platform::Close).is_err() {
            tracing::debug!("Notification adapter stopped");
        }
    }
}
