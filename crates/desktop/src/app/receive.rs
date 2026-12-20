//! Match each response to its initiating intent before changing the visible view.

use super::{
    events::{Message, Panel},
    jobs::{Job, Payload, Work, Write},
    model::App,
};
use iced::{Task, widget::operation};
use sillok::{
    error::SillokError as Error,
    local::api::{Reply, Request},
};

impl App {
    /// A result is accepted exactly once and only in its original session.
    pub fn receive(&mut self, job: Job, result: Result<Payload, Error>) -> Task<Message> {
        if matches!(job,Job::Stamp(r)|Job::Page(r)|Job::Report(r) if r!=self.revision) {
            return Task::none();
        }
        if matches!(job, Job::Network) {
            self.connecting = false;
        }
        if matches!(job, Job::Connections(r)|Job::Peers(r,_) if self.panel!=Panel::Share||r!=self.link_revision)
        {
            return Task::none();
        }
        if matches!(job, Job::Watch) {
            self.watching = false;
        }
        if matches!(job, Job::Write(_) | Job::Unlock | Job::Lock) {
            self.busy = false;
        }
        let reply = match result {
            Err(error) => return self.rejected(job, error),
            Ok(Payload::Account) => {
                return self.toast("Opened account security in your browser", None);
            }
            Ok(Payload::File(message)) => {
                let stage = if self
                    .gate
                    .report
                    .as_ref()
                    .is_some_and(|info| info.version.is_none())
                {
                    super::gate::Stage::Create
                } else {
                    super::gate::Stage::Unlock
                };
                self.gate.input(super::gate::GateInput::Visit(stage));
                self.gate.notice = Some(message);
                return Task::none();
            }
            Ok(Payload::Found(report)) => {
                self.gate.found(report);
                return operation::focus("password");
            }
            Ok(Payload::Reply(reply)) => *reply,
        };
        if matches!(reply, Reply::Locked) {
            return self.locked();
        }
        match (job, reply) {
            (Job::Inspect | Job::Unlock | Job::Metadata, Reply::State(state)) => {
                self.metadata(state)
            }
            (Job::Connections(revision), Reply::Connections(value)) => {
                if let Some(state) = &self.session {
                    self.share.load(
                        value,
                        sillok_wire::directory::Address {
                            account: state.account,
                            device: state.device,
                        },
                    );
                }
                if self.share.tab == super::sharing::Tab::Archives
                    && let Some(id) = self.share.selected
                {
                    return self.call(Job::Peers(revision, id), Request::Members(id));
                }
                Task::none()
            }
            (Job::Peers(_, id), Reply::Members(peers)) => {
                if self.share.selected == Some(id) {
                    self.share.peers = peers;
                }
                Task::none()
            }
            (Job::Network, Reply::Network(value)) => self.network_reply(value),
            (Job::Settings, Reply::Draft(value)) => self.apply_settings(value),
            (Job::RestoreDraft, Reply::Draft(value)) => self.restore_draft(value),
            (Job::Watch, Reply::Changed(_)) => self.call(Job::Metadata, Request::State),
            (
                Job::Stamp(_),
                Reply::Stamp {
                    profile,
                    account,
                    device,
                    generation,
                },
            ) => {
                if self.session.as_ref().is_none_or(|s| {
                    s.profile != profile || s.account != account || s.device != device
                }) {
                    return self.locked();
                }
                self.reuse(generation)
            }
            (Job::Page(_), Reply::Page(value)) => self.received_page(value),
            (Job::Report(_), Reply::Report(value)) => self.combine(value),
            (Job::InspectItem(key), Reply::Detail(detail)) => {
                if self.selected == Some(key)
                    && self.panel == Panel::Editor
                    && self.editor.as_ref().is_none_or(|form| !form.dirty)
                {
                    return self.loaded(detail);
                }
                Task::none()
            }
            (Job::Reminders(revision), Reply::Reminders(values)) => {
                if self.panel == Panel::Reminders && revision == self.review_revision {
                    self.reminders = Some(values);
                }
                Task::none()
            }
            (Job::Reviews(revision), Reply::Conflicts(values)) => {
                if self.panel == Panel::Review && revision == self.review_revision {
                    self.reviews = values;
                }
                Task::none()
            }
            (Job::History(key, append), Reply::History(rows)) => {
                if self.selected == Some(key) || self.editor.as_ref().is_some_and(|f| f.key == key)
                {
                    self.more_history = rows.len() == 128;
                    if !append {
                        self.history.clear();
                    }
                    self.history.extend(rows);
                    if self.history.len() > 256 {
                        self.history.drain(..self.history.len() - 256);
                    }
                }
                Task::none()
            }
            (Job::Reconcile(key), Reply::Detail(latest)) => {
                let Some(form) = self.editor.as_mut().filter(|f| f.key == key) else {
                    return Task::none();
                };
                let had_base = form.prior.is_some();
                if form.reconcile(latest, false) {
                    self.preview();
                    if had_base {
                        self.error = Some("Merged independent changes. Review and save.".into());
                        return self.changed();
                    }
                    return Task::none();
                }
                self.panel = Panel::Editor;
                self.fail("This item changed elsewhere. Review the two versions.")
            }
            (Job::Snooze(id), Reply::Snooze(bounds)) => {
                self.have_delay(id, bounds);
                Task::none()
            }
            (Job::Security, Reply::Security(layers)) => {
                if self.panel == Panel::Settings {
                    self.security = layers.iter().map(|layer| layer.line()).collect();
                }
                Task::none()
            }
            (Job::Log(id), Reply::Log(report)) => {
                if self.panel == Panel::Settings && id == self.log_revision {
                    self.log = report.lines();
                }
                Task::none()
            }
            (Job::Diagnostics, Reply::Diagnostics { issues, muted, .. }) => {
                self.issues = issues;
                self.muted = muted;
                Task::none()
            }
            (Job::Write(write), reply) => self.saved(*write, reply),
            (Job::Persist(revision), Reply::Ok) => {
                self.persisting = false;
                if self.draft_revision != revision {
                    self.unsaved = true;
                }
                self.flush()
            }
            (Job::Preferences, Reply::Ok) => {
                self.prefs_writing = false;
                if self.prefs_dirty {
                    self.persist_preferences()
                } else {
                    self.finish_close()
                }
            }
            (Job::Lock, _) => self.locked(),
            _ => self.fail("Unexpected reply. Check the installed helper version."),
        }
    }

    /// The renderer handles confirmation and feedback, never optimistic schedule changes.
    fn saved(&mut self, write: Write, reply: Reply) -> Task<Message> {
        let mut tasks = Vec::with_capacity(6);
        if let Reply::Archive(id) = reply {
            self.select_archive(id);
            if self.panel == Panel::Share {
                self.share.choose(id);
            }
        }
        if write.close {
            tasks.push(self.discard());
        }
        if self.panel == Panel::Bulk {
            self.bulk.clear();
            self.panel = Panel::Main;
        }
        if self.panel == Panel::Organize {
            self.organizer = Default::default();
            self.clear_filters();
        }
        if self.panel == Panel::Settings {
            tasks.push(self.call(Job::Diagnostics, Request::Diagnostics));
        }
        if write.animate && self.panel == Panel::Main {
            self.motion.begin(write.key, self.preferences.reduce_motion);
        }
        if let Some(key) = write.key
            && self.panel == Panel::Editor
        {
            tasks.push(self.history_page(key, false));
            if self.editor.as_ref().is_some_and(|e| !e.dirty) {
                tasks.push(self.call(Job::InspectItem(key), Request::Detail(key)));
            }
        }
        tasks.push(self.toast(write.label, write.undo));
        tasks.push(self.call(Job::Metadata, Request::State));
        Task::batch(tasks)
    }

    /// Preserve drafts and report actionable failures. Never automatically retry a mutation.
    fn rejected(&mut self, job: Job, error: Error) -> Task<Message> {
        if self.session.is_some()
            && (matches!(error.code(), "vault_locked" | "screen_locked")
                || matches!(job, Job::Watch))
        {
            let task = self.locked();
            self.error = Some("The helper session ended. Unlock or reconnect.".into());
            return task;
        }
        match job {
            Job::Write(write) if error.code() == "edit_conflict" => {
                if let Some(key) = write.key
                    && self.editor.as_ref().is_some_and(|f| f.key == key)
                {
                    return self.call(Job::Reconcile(key), Request::Detail(key));
                }
                self.error = Some("This row changed. Review its current value.".into());
                return self.fetch();
            }
            Job::Snooze(id)
                if self.delay.as_ref().is_some_and(|d| d.id == id)
                    && self.panel == Panel::Snooze =>
            {
                self.return_from_delay()
            }
            Job::Persist(_) => return self.persistence_error(error.to_string()),
            Job::Preferences => {
                self.prefs_writing = false;
                self.closing = None;
                self.lock_after_save = false;
            }
            Job::Stamp(_) | Job::Page(_) | Job::Report(_) => self.loading = false,
            Job::Unlock => {
                self.error = Some(error.to_string());
                return self.run(Job::Inspect, Work::Inspect);
            }
            Job::Settings => {
                self.settings_ready = true;
                self.error = Some(error.to_string());
                return self.fetch();
            }
            _ => {}
        }
        if error.code() == "missing_reference" && self.query.view.is_some() {
            self.page = None;
            self.report = None;
            return self
                .fail("A filter refers to unavailable data. Edit the saved view in Organize.");
        }
        self.fail(error.to_string())
    }
}
