//! Local commands share the desktop projection and form validation. No URL or arbitrary SQL input.
use crate::{
    bindings::decode,
    error::{Error, Result},
};
use jiff::{
    Timestamp,
    civil::{Date, Time},
};
use serde::{Deserialize, Serialize};
use sillok::{local::api::Request, vault::profile::Vault};
use sillok_core::{client::Ref, task::Change};
use sillok_forms::edit::{Creation, Editor};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Open {
    archive: Uuid,
    item: Option<Uuid>,
    creation: Creation,
    date: Date,
    time: Time,
    zone: String,
}

/// Check all three optimistic versions when a JS form crosses back into Rust.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    editor: Editor,
    schedule: Option<Uuid>,
    reminder: Option<Uuid>,
}

#[derive(Serialize)]
struct Comparison {
    overlap: bool,
    changes: Vec<String>,
    proposal: Draft,
}

impl Draft {
    /// Comparison changes no local data. Save reloads all three versions again.
    fn compare(mut self, vault: &Vault) -> Result<Comparison> {
        let current = match vault.detail(self.editor.key) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        self.schedule = current.revision;
        self.reminder = current.alert_version;
        let (overlap, changes) = match self.editor.review(Box::new(current)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(Comparison {
            overlap,
            changes,
            proposal: self,
        })
    }

    /// Reconstruct the private original from local storage. Reject stale writes before editing.
    fn load(mut self, vault: &Vault) -> Result<Editor> {
        let editor = &mut self.editor;
        if editor.item.id != editor.key.item {
            return Err(Error::Invalid);
        }
        if let Some(base) = editor.base {
            let current = match vault.detail(editor.key) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if current.version != base
                || self.schedule != current.revision
                || self.reminder != current.alert_version
            {
                return Err(Error::Form(
                    "This item changed. Compare the latest version, or save a separate copy.",
                ));
            }
            editor.prior = Some(Box::new(current));
        } else {
            editor.prior = None;
        }
        Ok(self.editor)
    }
}

/// Keep observed values with the form for encrypted draft recovery.
fn open(vault: &Vault, input: Open) -> Result<String> {
    let editor = match input.item {
        Some(item) => {
            let detail = match vault.detail(Ref {
                archive: input.archive,
                item,
            }) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            Editor::open(Box::new(detail), input.date, &input.zone, input.time)
        }
        None => Editor::new(
            input.archive,
            input.creation,
            input.date,
            &input.zone,
            input.time,
        ),
    };
    let prior = editor.prior.as_ref();
    encode(&Draft {
        schedule: prior.and_then(|d| d.revision),
        reminder: prior.and_then(|d| d.alert_version),
        editor,
    })
}

/// Produce compact JSON on the small worker boundary.
pub(crate) fn encode(value: &impl Serialize) -> Result<String> {
    let body = match serde_json::to_string(value) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(body)
}

/// Route local-only operations. Legacy import, IPC actions and platform delivery stay unavailable.
pub(crate) fn run(vault: &mut Vault, kind: &str, body: &str) -> Result<String> {
    let now = Timestamp::now();
    match kind {
        "alerts" => {
            let alerts = match vault.foreground(now) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            encode(&alerts)
        }
        "request" => {
            let request: Request = match decode(body) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            match &request {
                Request::State
                | Request::Connections
                | Request::Members(_)
                | Request::Page(_)
                | Request::Parents(_)
                | Request::Report { .. }
                | Request::Detail(_)
                | Request::HistoryPage { .. }
                | Request::History { .. }
                | Request::Conflicts { .. }
                | Request::Acknowledge { .. }
                | Request::Click { .. }
                | Request::Snooze(_)
                | Request::Act { .. }
                | Request::Archive { .. }
                | Request::Draft { .. }
                | Request::Resume(_)
                | Request::Security
                | Request::Doctor
                | Request::Travel { .. }
                | Request::Patch { .. }
                | Request::Mute { .. } => {}
                Request::Save { mutations, .. }
                    if mutations
                        .iter()
                        .all(|m| !matches!(m.change, Change::Legacy { .. })) => {}
                _ => return Err(Error::Invalid),
            }
            let reply = match vault.handle(request, now) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            encode(&reply)
        }
        "open" => {
            let input = match decode(body) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            open(vault, input)
        }
        "compare" => {
            let draft: Draft = match decode(body) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let result = match draft.compare(vault) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            encode(&result)
        }
        "preview" | "save" | "copy" => {
            let draft: Draft = match decode(body) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let mut editor = if kind == "copy" {
                let mut editor = draft.editor;
                editor.duplicate(vault.personal());
                editor
            } else {
                match draft.load(vault) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                }
            };
            let id = editor.key.archive;
            let archives = match vault.archives() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let shared = match archives.iter().find(|a| a.scope.archive == id) {
                Some(archive) => archive.kind == "shared",
                None => return Err(Error::Invalid),
            };
            if kind == "preview" {
                let week = match editor.week(now, vault.device(), shared) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                return encode(&week);
            }
            let edits = match editor.commands(now, vault.device(), shared) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if !edits.is_empty() {
                match vault.commit(id, edits, now) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
            }
            encode(&editor.key)
        }
        "status" => {
            let session = match vault.credentials() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            encode(&session.map(|c| (c.session.expires, c.quic)))
        }
        "transport" => {
            let enabled = match decode(body) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            match vault.set_quic(enabled) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            encode(&())
        }
        "forget" => {
            match vault.forget_session() {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            encode(&())
        }
        _ => Err(Error::Invalid),
    }
}
/// A separate in-memory image is populated using only the time zone, local clock and generated IDs.
pub(crate) fn synthetic(zone: &str) -> Result<Vault> {
    let mut vault = match Vault::memory(Uuid::now_v7(), None) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match sillok::vault::synthetic::populate(&mut vault, zone, Timestamp::now()) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(vault)
}
