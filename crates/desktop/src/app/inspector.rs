//! Editor lifecycle, stable selection and validation before submission.

use super::{
    events::{Message, Panel, Ui},
    jobs::{Job, Write},
    model::App,
};
use iced::{Task, widget::operation};
use jiff::Timestamp;
use sillok::local::api::Request;
use sillok_core::{
    client::{Detail, Ref},
    policy::Class,
};
use sillok_forms::edit::{Creation, Editor, Field};
use uuid::Uuid;

impl App {
    /// Keep an unfinished editor reachable across navigation.
    fn available(&mut self) -> bool {
        if self.editor.as_ref().is_some_and(|form| form.dirty) {
            self.error = Some("Resume and save the existing draft, or discard it first.".into());
            self.panel = Panel::Editor;
            false
        } else {
            true
        }
    }

    /// New entries never infer a shared archive or category from free text.
    pub fn create(&mut self, kind: Creation) -> Task<Message> {
        if !self.available() {
            return Task::none();
        }
        let archive = self.target();
        if self
            .archive(archive)
            .is_none_or(|a| !a.role.allows(Class::Edit))
        {
            return self.fail("Choose an archive where you can edit tasks.");
        }
        let mut form = Editor::new(
            archive,
            kind,
            self.query.date,
            &self.query.zone,
            self.start_time(),
        );
        if let Some(id) = self.query.category {
            form.item.categories.push(id);
        }
        self.editor = Some(Box::new(form));
        self.selected = None;
        self.history.clear();
        self.show_editor()
    }

    /// Read a bounded item and history in parallel. Late replies are checked by key.
    pub fn inspect(&mut self, key: Ref) -> Task<Message> {
        if self
            .editor
            .as_ref()
            .is_some_and(|e| e.key == key && e.dirty)
        {
            return self.show_editor();
        }
        if !self.available() {
            return Task::none();
        }
        self.explain = false;
        self.selected = Some(key);
        self.history.clear();
        self.editor = None;
        self.more_history = false;
        self.panel = Panel::Editor;
        self.more_schedules = false;
        self.error = None;
        Task::batch([
            self.call(Job::InspectItem(key), Request::Detail(key)),
            self.history_page(key, false),
        ])
    }

    /// Reveal and focus the primary input.
    pub fn show_editor(&mut self) -> Task<Message> {
        self.motion.begin(None, self.preferences.reduce_motion);
        self.panel = Panel::Editor;
        self.preview();
        operation::focus("title")
    }

    /// Keep at most two history pages resident.
    pub fn history_page(&self, key: Ref, more: bool) -> Task<Message> {
        let before = if more {
            self.history.last().map(|entry| entry.0)
        } else {
            None
        };
        self.call(Job::History(key, more), Request::History { key, before })
    }

    /// A background write cannot replace an in-progress form.
    pub fn loaded(&mut self, detail: Box<Detail>) -> Task<Message> {
        self.editor = Some(Box::new(Editor::open(
            detail,
            self.query.date,
            &self.query.zone,
            self.start_time(),
        )));
        self.show_editor()
    }

    /// Keep recurrence expansion out of layout, animation and text-only edits.
    pub fn preview(&mut self) {
        let state = match &self.session {
            Some(value) => value,
            None => return,
        };
        let form = match &mut self.editor {
            Some(value) => value,
            None => return,
        };
        let shared = state
            .archives
            .iter()
            .any(|a| a.scope.archive == form.key.archive && a.kind == "shared");
        form.refresh(self.now, state.device, shared);
    }

    /// Serialize editor changes for one transaction including alert preferences.
    pub fn save(&mut self) -> Task<Message> {
        let state = match &self.session {
            Some(value) => value,
            None => return Task::none(),
        };
        let form = match &mut self.editor {
            Some(value) => value,
            None => return Task::none(),
        };
        let key = form.key;
        let shared = state
            .archives
            .iter()
            .any(|a| a.scope.archive == key.archive && a.kind == "shared");
        let mutations = match form.commands(Timestamp::now(), state.device, shared) {
            Ok(edits) if edits.is_empty() => return self.discard(),
            Ok(edits) => edits,
            Err(message) => return self.fail(message),
        };
        let write = Write {
            close: true,
            key: Some(key),
            ..Write::simple("Saved")
        };
        self.write(
            Request::Save {
                archive: key.archive,
                mutations,
            },
            write,
        )
    }

    /// Rule and preference fields have distinct dirty bits to preserve occurrence identities.
    pub fn edit(&mut self, input: Ui) -> Task<Message> {
        let form = match &mut self.editor {
            Some(value) => value,
            None => return Task::none(),
        };
        let mut preview = true;
        match input {
            Ui::Field(field, value) => {
                form.input(field, value);
                if matches!(field, Field::MoveTime | Field::Quantity | Field::Reason) {
                    return Task::none();
                }
                preview = false;
            }
            Ui::Target(archive) if form.base.is_none() => form.duplicate(archive),
            Ui::ClearPauses => {
                form.schedule.clear_pauses = true;
                form.schedule.changed = true;
            }
            Ui::MoveOnce => return self.move_once(),
            Ui::Kind(kind) => form.kind(kind),
            Ui::Status(status) => {
                form.item.status = status;
                preview = false;
            }
            Ui::Rule(key, value) => form.schedule.set(key, value),
            Ui::FocusTimes => return operation::focus("times"),
            Ui::EditTime(edit) => return self.edit_time(edit),
            Ui::MoreSchedules => {
                self.more_schedules = !self.more_schedules;
                return Task::none();
            }
            Ui::DayMask(mask) => {
                form.schedule.days = mask;
                form.schedule.changed = true;
            }
            Ui::Preset(preset) => form.schedule.choose(preset),
            Ui::Weekday(day) if day < 7 => {
                form.schedule.days ^= 1 << day;
                form.schedule.changed = true;
            }
            Ui::Follow => {
                form.schedule.follow = !form.schedule.follow;
                form.schedule.changed = true;
            }
            Ui::PreviewDay(index) => {
                form.preview.selected = Some(index);
                return Task::none();
            }
            Ui::Advanced => {
                form.schedule.advanced = !form.schedule.advanced;
                return Task::none();
            }
            Ui::Reminder | Ui::Quiet | Ui::Strong | Ui::Sensitive => {
                form.schedule.alerts_changed = true;
                match input {
                    Ui::Reminder => form.schedule.enabled = !form.schedule.enabled,
                    Ui::Quiet => form.schedule.quiet = !form.schedule.quiet,
                    Ui::Strong => form.schedule.strong = !form.schedule.strong,
                    _ => form.schedule.sensitive = !form.schedule.sensitive,
                }
                preview = matches!(input, Ui::Reminder | Ui::Quiet);
            }
            Ui::Category(id) => {
                let ids = &mut form.item.categories;
                if ids.contains(&id) {
                    ids.retain(|old| *old != id);
                } else {
                    ids.push(id);
                }
                preview = false;
            }
            Ui::Move(parent) => {
                form.parent = match parent {
                    Some(id) => id.to_string(),
                    None => String::new(),
                }
            }
            Ui::Copy(archive) => {
                form.duplicate(archive);
                self.history.clear();
                self.selected = None;
            }
            Ui::Mute => {
                let key = form.key;
                let muted = form.prior.as_ref().is_none_or(|d| !d.muted);
                return self.write(
                    Request::Mute { key, muted },
                    Write {
                        key: Some(key),
                        ..Write::simple("Device preference saved")
                    },
                );
            }
            Ui::AcceptLatest | Ui::KeepProposed => {
                if let Some(latest) = form.conflict.take() {
                    if matches!(input, Ui::AcceptLatest) {
                        let erase = self.discard();
                        return Task::batch([erase, self.loaded(latest)]);
                    }
                    if !form.reconcile(latest, true) {
                        return self.fail("Resolve this change or restore the item first.");
                    }
                    self.error = None;
                }
            }
            _ => return Task::none(),
        }
        form.dirty = true;
        if preview {
            self.preview();
        }
        self.changed()
    }

    /// ID-only operations are restricted to the currently visible archive.
    pub fn choose_parent(&mut self, archive: Uuid, item: Uuid) -> Task<Message> {
        if self
            .editor
            .as_ref()
            .is_some_and(|form| form.key.archive == archive)
        {
            self.edit(Ui::Move(Some(item)))
        } else {
            self.fail("Choose a parent in this archive.")
        }
    }
}
