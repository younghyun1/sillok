//! The vault, roster, leases and decrypted state have one owning thread.

mod delivery;
#[cfg(target_os = "macos")]
mod requests;
mod scheduling;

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
    pub prompt: bool,
    pub out: Outputs,
    waiters: Vec<Responder>,
    pending: HashSet<Uuid>,
    #[cfg(target_os = "macos")]
    requests: requests::Requests,
    muted: bool,
    screens: crate::privacy::Screens,
    issues: VecDeque<&'static str>,
    armed: Deadline,
    generation: i64,
    service: sillok::vault::replica::status::Service,
}

impl Owner {
    /// Restore the durable deadline index once. Normal operations refresh only affected rows.
    pub fn new(
        mut vault: Vault,
        out: Outputs,
        screens: crate::privacy::Screens,
    ) -> Result<Self, Error> {
        let pending = !screens.hidden() && vault.drain_inbox().is_err();
        let generation = match vault.generation() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut state = Self {
            vault,
            prompt: false,
            out,
            generation,
            service: Default::default(),
            #[cfg(target_os = "macos")]
            requests: Default::default(),
            muted: false,
            screens,
            issues: VecDeque::new(),
            waiters: Vec::new(),
            pending: HashSet::new(),
            armed: Deadline {
                at: None,
                serial: 0,
            },
        };
        if pending {
            state.issue("Some queued submissions could not be processed. Unlock again to retry.");
        }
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
    pub fn run(
        &mut self,
        inbound: crossbeam_channel::Receiver<Event>,
    ) -> Option<(Responder, Reply)> {
        let session = self.vault.session();
        loop {
            let event = match inbound.recv_timeout(session.remaining()) {
                Ok(value) if !session.remaining().is_zero() => value,
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                _ => {
                    self.prompt = !self.waiters.iter().any(Responder::waiting);
                    self.revoke();
                    break;
                }
            };
            let local = match &event {
                Event::Local(..) => true,
                #[cfg(unix)]
                Event::Action(..) => true,
                _ => false,
            };
            let seen = self.generation;
            if matches!(event, Event::Reconcile) {
                self.out.sync.resume();
            }
            let reset = matches!(event, Event::Wake | Event::Reconcile);
            match event {
                Event::Quit => break,
                Event::Lock => {
                    self.revoke();
                    break;
                }
                Event::Sync(job) => {
                    job.run(&mut self.vault);
                    if matches!(self.vault.generation(),Ok(value) if value==seen) {
                        continue;
                    }
                }
                Event::Local(command, responder) => {
                    if matches!(*command, Request::Lock) {
                        return Some((responder, self.revoke()));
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

    /// A normal process exit preserves the grant. Only explicit lock or expiry revokes it.
    fn revoke(&self) -> Reply {
        match self.vault.revoke() {
            Ok(()) => Reply::Locked,
            Err(error) => {
                tracing::error!(code = error.code(), "Cannot revoke saved unlock");
                Reply::result(Err(Error::operation(
                    "revoke_failed",
                    "Helper stopped. Could not remove saved access. Check file permissions and lock again.",
                )))
            }
        }
    }

    /// A notification action remains available after screen lock. Private content does not.
    fn local(&mut self, request: Request, responder: Responder) {
        let mut result = match request {
            Request::Wait { .. } | Request::WaitVisible
                if match &request {
                    Request::Wait { generation } => {
                        *generation == self.generation && !self.screens.hidden()
                    }
                    _ => self.screens.hidden(),
                } =>
            {
                self.waiters.retain(Responder::waiting);
                if self.waiters.len() < 16 {
                    self.waiters.push(responder);
                    return;
                }
                Err(Error::Busy("Too many waiting views".into()))
            }
            Request::Click { handle, click } => self
                .vault
                .handle(Request::Click { handle, click }, Timestamp::now()),
            _ if self.screens.hidden() => Err(Error::operation(
                "screen_locked",
                "Unlock your desktop to view this profile.",
            )),
            Request::Wait { .. } | Request::WaitVisible => Ok(Reply::Changed(self.generation)),
            Request::Network(command) => {
                let replies = self.out.replies.clone();
                self.out.sync.submit(*command, move |reply| {
                    if replies.try_send((responder, reply)).is_err() {
                        tracing::debug!("Network operation recipient closed");
                    }
                });
                return;
            }
            Request::Log => match sillok::logging::snapshot() {
                Some(value) => Ok(Reply::Log(Box::new(value))),
                None => Err(Error::operation(
                    "logging_unavailable",
                    "Diagnostics unavailable.",
                )),
            },
            Request::ClearDiagnostics => {
                sillok::logging::clear();
                self.issues.clear();
                Ok(Reply::Ok)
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
        if let Ok(Reply::Connections(snapshot)) = &mut result {
            snapshot.local_relay = self.out.local_relay;
        }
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

    /// Schedule removal of registered banners before withdrawing the endpoint.
    pub fn stop(&mut self) {
        self.screens.update(crate::privacy::Source::Session, true);
        self.muted = true;
        for stream in self.waiters.drain(..) {
            if self.out.replies.try_send((stream, Reply::Locked)).is_err() {
                tracing::debug!("Lock subscriber disconnected");
            }
        }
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
