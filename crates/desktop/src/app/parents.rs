//! Keep one small objective page in the inspector. Search never changes a draft or its archive.
use super::{
    events::{Bulk, Message, Panel, Ui},
    jobs::{Job, later},
    model::App,
};
use iced::{Task, widget::operation};
use sillok::{
    local::api::Request,
    vault::parents::{Lookup, Matches},
};
use uuid::Uuid;

#[derive(Clone)]
pub enum Pick {
    Toggle,
    Filter(String),
    IncludeCompleted,
    Choose(Option<Uuid>),
    Page(u32),
}

#[derive(Default)]
pub struct Picker {
    pub revision: u64,
    pub open: bool,
    pub loading: bool,
    pub text: String,
    pub completed: bool,
    pub page: Matches,
    number: u32,
}

impl Picker {
    /// Invalidate inflight reads even if a new editor uses the same archive.
    pub fn clear(&mut self) {
        *self = Self {
            revision: self.revision.wrapping_add(1),
            ..Self::default()
        };
    }

    fn restart(&mut self) {
        self.number = 1;
    }
}

impl App {
    pub fn parent_event(&mut self, action: Pick) -> Task<Message> {
        if !matches!(self.panel, Panel::Editor | Panel::Bulk) {
            return Task::none();
        }
        let picker = &mut self.parents;
        let mut focus = false;
        match action {
            Pick::Toggle => {
                picker.open = !picker.open;
                if !picker.open {
                    picker.loading = false;
                    picker.revision = picker.revision.wrapping_add(1);
                    return Task::none();
                }
                focus = true;
            }
            Pick::Choose(item) => {
                if let Some(id) = item {
                    if !picker.open || picker.loading {
                        return Task::none();
                    }
                    let Some(index) = picker.page.items.iter().position(|r| r.id == id) else {
                        return Task::none();
                    };
                    picker.page.selected = Some(picker.page.items.swap_remove(index));
                } else {
                    picker.page.selected = None;
                }
                picker.open = false;
                picker.loading = false;
                picker.revision = picker.revision.wrapping_add(1);
                picker.text.clear();
                picker.restart();
                return if self.panel == Panel::Bulk {
                    self.batch(Bulk::Move(item))
                } else {
                    self.edit(Ui::Move(item))
                };
            }
            _ if !picker.open => return Task::none(),
            Pick::Filter(text) => {
                if text.len() > 512 {
                    return self.fail("Use a shorter parent search.");
                }
                picker.text = text;
                picker.restart();
                picker.loading = true;
                picker.revision = picker.revision.wrapping_add(1);
                return later(120, Message::FindParents(picker.revision));
            }
            Pick::IncludeCompleted => {
                picker.completed = !picker.completed;
                picker.restart();
            }
            _ if picker.loading => return Task::none(),
            Pick::Page(number) => picker.number = number.max(1),
        }
        let lookup = self.find_parents();
        if focus {
            Task::batch([lookup, operation::focus("find-parent")])
        } else {
            lookup
        }
    }

    /// Resolve the current parent even when it is outside the active list or has been completed.
    pub fn find_parents(&mut self) -> Task<Message> {
        let (archive, chosen, exclude) = match self.panel {
            Panel::Editor => match self.editor.as_deref() {
                Some(editor) => {
                    let selected = match Uuid::parse_str(&editor.parent) {
                        Ok(id) => Some(id),
                        Err(_) => None,
                    };
                    if selected.is_none() && !self.parents.open {
                        return Task::none();
                    }
                    (editor.key.archive, selected, vec![editor.key.item])
                }
                None => return Task::none(),
            },
            Panel::Bulk => match self.bulk.first() {
                Some(first) if self.bulk.iter().all(|r| r.archive == first.archive) => (
                    first.archive,
                    None,
                    self.bulk.iter().map(|r| r.item).collect(),
                ),
                _ => return Task::none(),
            },
            _ => return Task::none(),
        };
        let picker = &mut self.parents;
        picker.revision = picker.revision.wrapping_add(1);
        picker.loading = true;
        let job = Job::Parents(picker.revision);
        let input = Lookup {
            archive,
            chosen,
            exclude,
            text: picker.text.clone(),
            completed: picker.completed,
            exact_task: self.panel == Panel::Editor
                && self
                    .editor
                    .as_ref()
                    .is_some_and(|form| form.creation != sillok_forms::edit::Creation::Objective),
            after: None,
            number: Some(picker.number.max(1)),
        };
        self.call(job, Request::Parents(input))
    }
}
