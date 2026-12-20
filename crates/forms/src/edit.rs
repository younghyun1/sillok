//! The inspector owns one draft and preserves its last observed version for three-way merge.

use super::{
    parse,
    schedule::{Preset, Schedule},
};
use jiff::{
    Timestamp,
    civil::{Date, Time},
};
use serde::{Deserialize, Serialize};
use sillok_core::{
    client::{Detail, Ref},
    task::{Item, Kind, Status},
};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Creation {
    Task,
    Chore,
    Log,
    Objective,
}

impl Creation {
    /// Capture is explicit. It never guesses a destination from free text.
    pub fn label(self) -> &'static str {
        match self {
            Self::Task => "Task",
            Self::Chore => "Chore",
            Self::Log => "Log",
            Self::Objective => "Objective",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Title,
    Purpose,
    Notes,
    Tags,
    Date,
    Icon,
    Accent,
    Parent,
    Reason,
    MoveTime,
    Quantity,
    ArchiveName,
    BulkDate,
}

/// These fields alone may be persisted in the encrypted, device-local draft table.
#[derive(Serialize, Deserialize)]
pub struct Editor {
    pub key: Ref,
    pub creation: Creation,
    pub item: Item,
    pub schedule: Schedule,
    pub date: String,
    pub purpose: String,
    pub note: String,
    pub parent: String,
    pub tags: String,
    pub accent: String,
    pub reason: String,
    pub move_time: String,
    pub quantity: String,
    pub dirty: bool,
    pub base: Option<Uuid>,
    #[serde(skip)]
    pub prior: Option<Box<Detail>>,
    #[serde(skip)]
    pub conflict: Option<Box<Detail>>,
    #[serde(skip)]
    pub preview: Vec<String>,
}

impl Editor {
    /// Keep only one editable copy. Prior values are retained for conflict handling.
    pub fn new(archive: Uuid, creation: Creation, date: Date, zone: &str, start: Time) -> Self {
        let id = Uuid::now_v7();
        let mut form = Self {
            key: Ref { archive, item: id },
            creation,
            item: Item {
                id,
                ..Item::default()
            },
            schedule: Schedule::new(date, zone, start),
            date: String::new(),
            purpose: String::new(),
            note: String::new(),
            parent: String::new(),
            tags: String::new(),
            accent: String::new(),
            reason: "No longer needed".into(),
            move_time: String::new(),
            quantity: String::new(),
            dirty: false,
            base: None,
            prior: None,
            conflict: None,
            preview: Vec::new(),
        };
        form.kind(creation);
        form.dirty = false;
        form
    }

    /// Loading a chore does not automatically edit its schedule.
    pub fn open(detail: Box<Detail>, date: Date, zone: &str, start: Time) -> Self {
        let creation = match (&detail.item.kind, &detail.plan) {
            (Kind::Objective, _) => Creation::Objective,
            (_, Some(_)) => Creation::Chore,
            _ => Creation::Task,
        };
        let mut form = Self::new(detail.archive, creation, date, zone, start);
        form.key.item = detail.item.id;
        form.item = detail.item.clone();
        form.fields();
        if let Some(plan) = detail.plan.as_ref() {
            form.schedule = Schedule::load(plan, &detail.reminder);
        }
        form.base = Some(detail.version);
        form.prior = Some(detail);
        form
    }

    /// Hydrate text inputs once instead of formatting dates and UUIDs in the view.
    pub fn fields(&mut self) {
        self.date = display(self.item.due.as_ref());
        self.purpose = display(self.item.purpose.as_ref());
        self.note = display(self.item.note.as_ref());
        self.parent = display(self.item.parent.as_ref());
        self.tags = self.item.tags.join(", ");
        self.accent = match self.item.accent {
            Some(value) => format!("#{value:06X}"),
            None => String::new(),
        };
    }

    pub fn kind(&mut self, kind: Creation) {
        self.creation = kind;
        self.item.kind = if kind == Creation::Objective {
            Kind::Objective
        } else {
            Kind::Task
        };
        if self.prior.is_none() {
            self.item.status = if kind == Creation::Log {
                Status::Completed
            } else {
                Status::Open
            };
        }
        if kind == Creation::Chore && self.schedule.preset == Preset::Once {
            self.schedule.choose(Preset::Daily);
        }
        self.dirty = true;
    }

    pub fn input(&mut self, field: Field, value: String) {
        if !matches!(field, Field::MoveTime | Field::Quantity | Field::Reason) {
            self.dirty = true;
        }
        match field {
            Field::Title => self.item.title = value,
            Field::Purpose => self.purpose = value,
            Field::Notes => self.note = value,
            Field::Tags => self.tags = value,
            Field::Date => self.date = value,
            Field::Icon => self.item.icon = value,
            Field::Accent => self.accent = value,
            Field::Parent => self.parent = value,
            Field::Reason => self.reason = value,
            Field::MoveTime => self.move_time = value,
            Field::Quantity => self.quantity = value,
            Field::ArchiveName | Field::BulkDate => {}
        }
    }

    /// Canonicalize only when saving. Partial Unicode and date composition remain undisturbed.
    pub fn read_fields(&mut self) -> Result<(), &'static str> {
        self.item.title = self.item.title.trim().into();
        self.item.note = nonempty(&self.note);
        self.item.purpose = nonempty(&self.purpose);
        let mut tags = Vec::new();
        for raw in self
            .tags
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|s| !s.is_empty())
        {
            if !tags.iter().any(|tag: &String| tag == raw) {
                tags.push(raw.to_owned());
            }
        }
        self.item.tags = tags;
        let due = match parse::optional(&self.date, "Enter a due date as YYYY-MM-DD.") {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        self.item.due = due;
        let parent = match parse::optional(&self.parent, "Choose a parent in this archive.") {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        self.item.parent = parent;
        let color = self.accent.trim().trim_start_matches('#');
        self.item.accent = if color.is_empty() {
            None
        } else {
            match u32::from_str_radix(color, 16) {
                Ok(value) if color.len() == 6 => Some(value),
                _ => return Err("Use a six-digit accent, such as #128273."),
            }
        };
        if self.item.validate().is_err() {
            return Err("Enter a title and check the tag, category and text limits.");
        }
        Ok(())
    }

    /// Compute only a small preview after an edit. Never expand a rule from a redraw.
    pub fn refresh(&mut self, now: Timestamp, device: Uuid, shared: bool) {
        self.preview.clear();
        if self.creation != Creation::Chore {
            return;
        }
        let prior = self.prior.as_ref().and_then(|old| old.plan.as_ref());
        let plan = match self.schedule.plan(prior, now, device, shared) {
            Ok(value) => value,
            Err(message) => {
                self.preview.push(message.into());
                return;
            }
        };
        match plan.rule.upcoming(now, Timestamp::MAX, None, 3) {
            Ok(slots) => {
                for slot in slots {
                    let flag = if slot.paused {
                        " · paused"
                    } else if slot.skipped {
                        " · skipped"
                    } else if slot.adjusted {
                        " · clock change"
                    } else {
                        ""
                    };
                    self.preview
                        .push(format!("{}{flag}", slot.wall.strftime("%a %d %b %H:%M")));
                }
                if self.preview.is_empty() {
                    self.preview
                        .push("No future times in this schedule.".into());
                }
            }
            Err(_) => self
                .preview
                .push("The preview could not be calculated.".into()),
        }
    }
}

/// An optional label is absent if it is all whitespace.
fn nonempty(value: &str) -> Option<String> {
    let text = value.trim();
    (!text.is_empty()).then(|| text.to_owned())
}
fn display(value: Option<&impl std::fmt::Display>) -> String {
    match value {
        Some(v) => v.to_string(),
        None => String::new(),
    }
}
