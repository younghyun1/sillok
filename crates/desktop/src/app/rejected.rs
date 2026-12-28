//! Recover from rejected reads and writes at the current session boundary.
use super::{
    events::{Message, Panel},
    jobs::{Job, Work},
    model::App,
};
use iced::Task;
use sillok::{error::SillokError as Error, local::api::Request};

impl App {
    /// Preserve drafts and report actionable failures. Never automatically retry a mutation.
    pub(super) fn rejected(&mut self, job: Job, error: Error) -> Task<Message> {
        if error.code() == "screen_locked"
            && (self.session.is_some() || matches!(job, Job::Inspect | Job::Unlock))
        {
            // Drop the full UI while hidden. Only the visibility signal can restore it.
            drop(self.locked());
            self.gate.stage = super::gate::Stage::Inspect;
            return self.call(Job::Visible, Request::WaitVisible);
        }
        if matches!(job, Job::Visible)
            || (matches!(job, Job::Inspect) && error.code() == "vault_locked")
        {
            return self.locked();
        }
        if self.session.is_some() && (error.code() == "vault_locked" || matches!(job, Job::Watch)) {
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
            Job::Network
                if error.code() == "sign_in"
                    && self.panel == Panel::Share
                    && self.share.info.as_ref().is_some_and(|info| info.signed_in) =>
            {
                self.share.tab = super::sharing::Tab::Account;
                return self.fail("Choose Verify again on this device, then retry within five minutes. Your archive changes are still saved.");
            }
            Job::Preferences => {
                self.prefs_writing = false;
                self.closing = None;
                self.lock_after_save = false;
            }
            Job::Stamp(_) | Job::Page(_) | Job::Report(_) => {
                self.loading = false;
                if self.turning {
                    self.turning = false;
                    self.cache.restore_page(&mut self.query);
                }
            }
            Job::Unlock => {
                if error.code() == "credential_unavailable" {
                    self.gate.password_only = true;
                }
                self.error = Some(error.to_string());
                return self.run(Job::Inspect, Work::Inspect(false));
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
