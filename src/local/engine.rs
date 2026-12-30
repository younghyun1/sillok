//! Single storage owner dispatch for desktop, mobile and standalone operations.

use super::api::{Reply, Request, State};
#[cfg(not(target_arch = "wasm32"))]
use super::work;
use crate::{error::SillokError as Error, vault::profile::Vault};
use jiff::Timestamp;

impl Vault {
    /// A short consistent snapshot used at launch and when navigation metadata changes.
    pub fn state(&self) -> Result<State, Error> {
        let generation = match self.generation() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let archives = match self.archives() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let catalog = match self.catalog(None) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let wake = match self.wake_at() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(State {
            profile: self.profile(),
            account: self.account(),
            device: self.device(),
            work: self.work(),
            personal: self.personal(),
            generation,
            wake,
            archives,
            catalog,
        })
    }

    /// Wait and Lock need an owning runtime so that references and watchers are drained in order.
    pub fn handle(&mut self, request: Request, now: Timestamp) -> Result<Reply, Error> {
        match request {
            #[cfg(not(target_arch = "wasm32"))]
            Request::DrainInbox => match self.drain_inbox() {
                Ok(()) => Ok(Reply::Ok),
                Err(error) => Err(error),
            },
            Request::Stamp => {
                let generation = match self.generation() {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok(Reply::Stamp {
                    profile: self.profile(),
                    account: self.account(),
                    device: self.device(),
                    generation,
                })
            }
            Request::State => {
                let state = match self.state() {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok(Reply::State(Box::new(state)))
            }
            Request::Travel { request, apply } => {
                let generation = match self.travel(request, apply, now) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok(Reply::Changed(generation))
            }
            Request::Parents(input) => match self.parents(&input) {
                Ok(page) => Ok(Reply::Parents(page)),
                Err(error) => Err(error),
            },
            Request::Page(query) => {
                let page = match self.page(&query, now) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok(Reply::Page(page))
            }
            Request::Report { query, days } => {
                let report = match self.report(&query, days, now) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok(Reply::Report(report))
            }
            Request::Detail(key) => {
                let item = match self.inspect_item(key, now) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok(Reply::Detail(Box::new(item)))
            }
            Request::Conflicts { archive, before } => {
                let records = match self.conflicts(archive, before) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok(Reply::Conflicts(records))
            }
            Request::Acknowledge { archive, operation } => {
                let generation = match self.acknowledge(archive, operation, now) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok(Reply::Changed(generation))
            }
            Request::HistoryPage { key, number, limit } => {
                match self.history_page(key, number, limit) {
                    Ok(page) => Ok(Reply::HistoryPage {
                        pagination: page.pagination,
                        rows: page.rows,
                    }),
                    Err(error) => Err(error),
                }
            }
            Request::History { key, before, limit } => {
                let count = match limit {
                    Some(n) => n,
                    None => 128,
                };
                let history = match self.history_slice(key, before, count) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok(Reply::History(history))
            }
            Request::Patch {
                archive,
                targets,
                action,
            } => {
                let value = match self.patch(archive, &targets, action, now) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok(Reply::Changed(value))
            }
            Request::Save { archive, mutations } => {
                let value = match self.commit(archive, mutations, now) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok(Reply::Changed(value))
            }
            Request::Snooze(at) => {
                let bounds = match self.snooze_bounds(&at, now) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok(Reply::Snooze(bounds))
            }
            Request::Act {
                id,
                occasion,
                outcome,
                supersedes,
            } => {
                let value = match self.act(id, *occasion, outcome, supersedes, now) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok(Reply::Changed(value))
            }
            Request::Reminders => {
                let values = match self.reminders(now) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok(Reply::Reminders(values))
            }
            Request::Resolve { handle, click } => {
                let value = match self.resolve(handle, click, now, true) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok(Reply::Changed(value))
            }
            Request::Click { handle, click } => {
                let value = match self.click(handle, click, now) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok(Reply::Changed(value))
            }
            Request::Archive { name, shared } => {
                let id = match self.add_archive(&name, shared) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok(Reply::Archive(id))
            }
            Request::Mute { key, muted } => {
                match self.mute(key, muted, now) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                let value = match self.generation() {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok(Reply::Changed(value))
            }
            Request::Draft { key, content } => {
                match self.draft(key, &content, now) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                Ok(Reply::Ok)
            }
            Request::Resume(key) => {
                let value = match self.resume(key) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok(Reply::Draft(value))
            }
            Request::Security => {
                let layers = match self.security() {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok(Reply::Security(layers))
            }
            Request::Doctor => {
                match self.doctor() {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                Ok(Reply::Ok)
            }
            #[cfg(not(target_arch = "wasm32"))]
            Request::Work(work) => {
                let outcome = match work::run(self, *work) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok(Reply::Work(outcome))
            }
            Request::Connections => {
                let value = match self.connections() {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok(Reply::Connections(Box::new(value)))
            }
            Request::Members(id) => {
                let value = match self.peers(id) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok(Reply::Members(value))
            }
            #[cfg(not(target_arch = "wasm32"))]
            Request::Log => Err(super::api::unexpected()),
            Request::Network(_)
            | Request::Diagnostics
            | Request::ClearDiagnostics
            | Request::TestAlert
            | Request::ForgetDevice
            | Request::ToggleMute
            | Request::Wait { .. }
            | Request::WaitVisible
            | Request::Lock => Err(super::api::unexpected()),
        }
    }
}
