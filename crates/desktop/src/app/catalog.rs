//! Archive-scoped category trees and bounded, saved boolean predicates.

use super::{events::Message, jobs::Write, model::App};
use iced::Task;
use sillok::local::api::Request;
use sillok_core::{
    client::Ref,
    task::{Category, Change, Label},
    view::{Grouping, Predicate, View},
};
use sillok_forms::mutations::change;
use uuid::Uuid;

/// Conditions remain typed from the selector to the replay engine.
#[derive(Clone)]
pub enum CatalogEdit {
    New(bool),
    Edit(Ref, bool),
    Archive(Uuid),
    Name(String),
    Icon(String),
    Color(String),
    Tag(String),
    Order(String),
    From(String),
    Through(String),
    AddDue,
    Repository(String),
    Parent(Option<Uuid>),
    FilterParents(Option<String>),
    PageParents(usize),
    Condition(Predicate),
    Remove(u8, usize),
    Clause(u8),
    Group(Grouping),
    Apply,
    RemoveDefinition,
    CreateArchive(bool),
    Compact,
}

#[derive(Default)]
pub struct Organizer {
    pub archive: Option<Uuid>,
    pub id: Option<Uuid>,
    pub base: Option<Uuid>,
    pub filter: bool,
    pub name: String,
    pub icon: String,
    pub color: String,
    pub parent: Option<Uuid>,
    pub parent_search: Option<String>,
    pub parent_page: usize,
    pub clause: u8,
    pub terms: [Vec<Predicate>; 3],
    pub tag: String,
    pub group: Option<Grouping>,
    pub compact: bool,
    pub order: String,
    pub from: String,
    pub through: String,
    pub repository: String,
    pub archive_name: String,
    pub confirm: bool,
}

impl Organizer {
    /// Build one atomic versioned command after validating the form.
    fn command(&self, remove: bool) -> Result<Change, &'static str> {
        let id = match self.id {
            Some(value) => value,
            None => Uuid::now_v7(),
        };
        if remove {
            let base = match self.base {
                Some(value) => value,
                None => return Err("Choose a saved definition."),
            };
            return Ok(if self.filter {
                Change::Forget { base, view: id }
            } else {
                Change::Ungroup { base, category: id }
            });
        }
        let name = match Label::try_new(self.name.as_str()) {
            Ok(value) => value,
            Err(_) => return Err("Enter a name up to 96 characters."),
        };
        let position = match self.order.trim() {
            "" => 0,
            raw => match raw.parse::<i32>() {
                Ok(v) => v,
                Err(_) => return Err("Use a whole number for the sort order."),
            },
        };
        if self.filter {
            let [all, any, exclude] = self.terms.clone();
            let group = match self.group {
                Some(value) => value,
                None => Grouping::None,
            };
            let view = View {
                id,
                name,
                all,
                any,
                exclude,
                compact: self.compact,
                position,
                group,
            };
            return Ok(Change::Filter {
                base: self.base,
                view,
            });
        }
        let hex = self.color.trim().trim_start_matches('#');
        let accent = if hex.is_empty() {
            None
        } else {
            match u32::from_str_radix(hex, 16) {
                Ok(v) if hex.len() == 6 => Some(v),
                _ => return Err("Choose a six-digit accent color."),
            }
        };
        let category = Category {
            id,
            name,
            icon: self.icon.clone(),
            accent,
            parent: self.parent,
            position,
        };
        Ok(Change::Group {
            base: self.base,
            category,
        })
    }
}

impl App {
    /// Load an existing definition without rewriting fields the user did not change.
    fn load_definition(&mut self, key: Ref, filter: bool) {
        let state = match &self.session {
            Some(value) => value,
            None => return,
        };
        let mut form = Organizer {
            archive: Some(key.archive),
            id: Some(key.item),
            filter,
            ..Organizer::default()
        };
        if filter {
            let found = state
                .catalog
                .views
                .iter()
                .find(|(a, _, v)| *a == key.archive && v.id == key.item);
            let Some((_, version, view)) = found else {
                return;
            };
            form.base = Some(*version);
            form.name = view.name.to_string();
            form.terms = [view.all.clone(), view.any.clone(), view.exclude.clone()];
            form.order = view.position.to_string();
            form.compact = view.compact;
            form.group = Some(view.group);
        } else {
            let found = state
                .catalog
                .groups
                .iter()
                .find(|(a, _, v)| *a == key.archive && v.id == key.item);
            let Some((_, version, category)) = found else {
                return;
            };
            form.base = Some(*version);
            form.name = category.name.to_string();
            form.parent = category.parent;
            form.order = category.position.to_string();
            form.icon = category.icon.clone();
            if let Some(color) = category.accent {
                form.color = format!("#{color:06X}");
            }
        }
        self.organizer = form;
    }

    /// Every edit belongs to the explicitly chosen archive.
    pub fn organize(&mut self, action: CatalogEdit) -> Task<Message> {
        use CatalogEdit::*;
        let target = self.target();
        let form = &mut self.organizer;
        if !matches!(action, RemoveDefinition) {
            form.confirm = false;
        }
        match action {
            New(filter) => {
                *form = Organizer {
                    filter,
                    archive: form.archive,
                    ..Organizer::default()
                }
            }
            Edit(key, filter) => self.load_definition(key, filter),
            Archive(id) => {
                *form = Organizer {
                    filter: form.filter,
                    archive: Some(id),
                    ..Organizer::default()
                }
            }
            Name(value) => form.name = value,
            Icon(value) => form.icon = value,
            Color(value) => form.color = value,
            Parent(value) => {
                form.parent = value;
                form.parent_search = None;
            }
            FilterParents(text) => {
                form.parent_search = text;
                form.parent_page = 0;
            }
            PageParents(page) => form.parent_page = page,
            Tag(value) => form.tag = value,
            Order(value) => form.order = value,
            Repository(value) => form.repository = value,
            From(value) => form.from = value,
            Through(value) => form.through = value,
            AddDue => {
                let (from, through) = match (
                    form.from.trim().parse::<jiff::civil::Date>(),
                    form.through.trim().parse::<jiff::civil::Date>(),
                ) {
                    (Ok(from), Ok(through)) if from <= through => (from, through),
                    _ => return self.fail("Enter a date range in year-month-day order."),
                };
                return self.organize(Condition(Predicate::Due { from, through }));
            }
            Compact => form.compact = !form.compact,
            Condition(test) => {
                if form.terms.iter().map(Vec::len).sum::<usize>() >= 64 {
                    return self.fail("Use up to 64 conditions.");
                }
                if let Some(tests) = form.terms.get_mut(usize::from(form.clause)) {
                    if !tests.contains(&test) {
                        tests.push(test);
                    }
                    form.tag.clear();
                    form.repository.clear();
                }
            }
            Clause(value) => form.clause = value.min(2),
            Group(value) => form.group = Some(value),
            Remove(n, index) => {
                if let Some(terms) = form.terms.get_mut(usize::from(n))
                    && index < terms.len()
                {
                    terms.remove(index);
                }
            }
            CreateArchive(shared) => {
                let name = form.archive_name.trim().to_owned();
                if name.is_empty() {
                    return self.fail("Name the new archive.");
                }
                return self.write(
                    Request::Archive { name, shared },
                    Write::simple("Archive created"),
                );
            }
            Apply | RemoveDefinition => {
                let remove = matches!(action, RemoveDefinition);
                if remove && !form.confirm {
                    form.confirm = true;
                    return Task::none();
                }
                let entry = match form.command(remove) {
                    Ok(v) => v,
                    Err(message) => return self.fail(message),
                };
                let archive = match form.archive {
                    Some(value) => value,
                    None => target,
                };
                return self.write(
                    Request::Save {
                        archive,
                        mutations: vec![change(entry)],
                    },
                    Write::simple(if remove { "Removed" } else { "Saved" }),
                );
            }
        }
        Task::none()
    }
}
