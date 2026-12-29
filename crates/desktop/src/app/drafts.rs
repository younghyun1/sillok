//! Coalesce keystrokes, serialize writes and flush encrypted state on close or Lock Vault.

use super::{
    events::{Message, Panel},
    jobs::{Job, later},
    model::App,
};
use iced::{Task, window};
use sillok::local::api::Request;
use sillok_core::client::{Detail, Draft, Ref};
use sillok_forms::edit::Editor;
use uuid::Uuid;

impl App {
    /// Reserved IDs are outside the v7 item namespace. Drafts stay inside the encrypted profile.
    pub fn reserved(&self, draft: bool) -> Ref {
        Ref {
            archive: match &self.session {
                Some(s) => s.personal,
                None => Uuid::nil(),
            },
            item: Uuid::from_u128(u128::from(draft)),
        }
    }

    /// Coalesce repeated changes into the newest serialized value.
    pub fn persist_preferences(&mut self) -> Task<Message> {
        if !self.settings_ready || self.session.is_none() {
            return Task::none();
        }
        if self.prefs_writing {
            self.prefs_dirty = true;
            return Task::none();
        }
        self.prefs_dirty = false;
        self.prefs_writing = true;
        self.preferences.selected = self.selected;
        let content = match serde_json::to_string(&self.preferences) {
            Ok(value) => value,
            Err(_) => {
                self.prefs_writing = false;
                return self.fail("Could not encode display settings.");
            }
        };
        self.call(
            Job::Preferences,
            Request::Draft {
                key: self.reserved(false),
                content,
            },
        )
    }

    /// Keep a single recoverable inspector. Other navigation never destroys it.
    pub fn changed(&mut self) -> Task<Message> {
        self.draft_revision += 1;
        self.unsaved = true;
        self.draft_available = true;
        later(260, Message::Draft(self.draft_revision))
    }

    /// Never acknowledge a write that predates the latest edit.
    pub fn flush(&mut self) -> Task<Message> {
        if self.persisting || !self.unsaved {
            return self.finish_close();
        }
        let content = match &self.editor {
            Some(form) if form.dirty => match serde_json::to_string(form) {
                Ok(value) => value,
                Err(_) => return self.persistence_error("Could not encode the draft."),
            },
            _ => String::new(),
        };
        self.persisting = true;
        self.unsaved = false;
        self.call(
            Job::Persist(self.draft_revision),
            Request::Draft {
                key: self.reserved(true),
                content,
            },
        )
    }

    /// Keeping a draft available is explicit, including after a failed write.
    pub fn persistence_error(&mut self, message: impl Into<String>) -> Task<Message> {
        self.persisting = false;
        self.unsaved = true;
        self.closing = None;
        self.lock_after_save = false;
        self.fail(message)
    }

    /// Deletion of an older saved draft must come after its last in-flight write.
    pub fn discard(&mut self) -> Task<Message> {
        self.editor = None;
        self.load_fields();
        self.history.clear();
        self.panel = Panel::Main;
        self.draft_revision += 1;
        self.unsaved = self.draft_available || self.persisting || self.unsaved;
        self.draft_available = false;
        self.flush()
    }

    /// A recovered edit must load its base item before another save.
    pub fn restore_draft(&mut self, draft: Option<Draft>) -> Task<Message> {
        let Some(draft) = draft else {
            return Task::none();
        };
        if self.editor.is_some() {
            return Task::none();
        }
        let mut editor: Box<Editor> = match serde_json::from_str(&draft.content) {
            Ok(value) => value,
            Err(_) => {
                return self
                    .fail("This draft belongs to another version. Its contents were preserved.");
            }
        };
        let key = editor.key;
        if self
            .archive(key.archive)
            .is_none_or(|a| !a.role.allows(sillok_core::policy::Class::Edit))
        {
            return self.fail("The saved draft requires edit access to its archive.");
        }
        editor.dirty = true;
        let reload = editor.base.is_some();
        self.editor = Some(editor);
        self.load_fields();
        self.draft_available = true;
        self.preview();
        if reload {
            return self.call(Job::RestoreItem(key), Request::Detail(key));
        }
        Task::none()
    }

    /// A window close leaves the trusted helper active. Lock Vault explicitly shuts it down.
    pub fn close(&mut self, id: Option<window::Id>) -> Task<Message> {
        if self.busy {
            return self.fail("Wait for the pending change to finish.");
        }
        self.closing = id;
        self.lock_after_save = id.is_none();
        if self.session.is_none() {
            return self.finish_close();
        }
        let prefs = self.persist_preferences();
        Task::batch([prefs, self.flush()])
    }

    /// Never race the last draft and UI state writes with helper shutdown.
    pub fn finish_close(&mut self) -> Task<Message> {
        if self.unsaved || self.persisting || self.prefs_writing || self.prefs_dirty {
            return Task::none();
        }
        if let Some(id) = self.closing.take() {
            return window::close(id);
        }
        if self.lock_after_save {
            self.busy = true;
            self.lock_after_save = false;
            return self.call(Job::Lock, Request::Lock);
        }
        Task::none()
    }
}

/// Item, schedule and reminder edits have independent versions. Child counts,
/// device mute state and explanations can change without affecting the draft.
pub(super) fn current_base(form: &Editor, latest: &Detail) -> bool {
    let Some(prior) = form.prior.as_deref() else {
        return false;
    };
    latest.archive == form.key.archive
        && prior.archive == latest.archive
        && latest.item.id == form.key.item
        && prior.item.id == latest.item.id
        && form.item.id == latest.item.id
        && latest.reason.is_none()
        && prior.reason.is_none()
        && form.base == Some(latest.version)
        && prior.version == latest.version
        && prior.revision == latest.revision
        && prior.alert_version == latest.alert_version
}
