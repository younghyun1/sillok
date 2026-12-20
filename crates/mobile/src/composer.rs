//! A lossless native form keeps the three independent observed versions. Text input is validated at save.
use crate::{
    error::{Fault, Result, id},
    library::ItemRef,
};
use sillok_core::task::Status;
use sillok_forms::{
    edit::{Creation, Editor},
    schedule::{Preset, RuleField as F},
};
use std::collections::HashMap;
use uuid::Uuid;

#[derive(uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct Composer {
    pub slot: String,
    /// For comparison only. Saves always obtain a fresh original from the vault.
    pub observed: Option<String>,
    pub explanation: Vec<String>,
    pub identity: ItemRef,
    pub revision: Option<String>,
    pub preference: Option<String>,
    pub kind: String,
    pub status: String,
    pub title: String,
    pub purpose: String,
    pub note: String,
    pub tags: String,
    pub parent: String,
    pub due: String,
    pub icon: String,
    pub accent: String,
    pub categories: Vec<String>,
    pub preset: String,
    pub fields: HashMap<String, String>,
    pub days: u8,
    pub strong: bool,
    pub private_text: bool,
    pub enabled: bool,
    pub quiet: bool,
    pub defer: bool,
    pub follow: bool,
    pub last: bool,
    pub clear_pauses: bool,
}

const FIELDS: [(F, &str); 20] = [
    (F::Start, "start"),
    (F::Times, "times"),
    (F::Zone, "zone"),
    (F::Step, "step"),
    (F::Through, "through"),
    (F::Count, "count"),
    (F::WindowStart, "windowStart"),
    (F::WindowEnd, "windowEnd"),
    (F::MonthDay, "monthDay"),
    (F::Month, "month"),
    (F::WeekStart, "weekStart"),
    (F::Target, "target"),
    (F::QuietFrom, "quietFrom"),
    (F::QuietUntil, "quietUntil"),
    (F::PauseFrom, "pauseFrom"),
    (F::PauseUntil, "pauseUntil"),
    (F::Unit, "unit"),
    (F::Scale, "scale"),
    (F::Amount, "amount"),
    (F::Assignee, "assignee"),
];

fn text(id: Uuid) -> String {
    id.to_string()
}

impl TryFrom<Editor> for Composer {
    type Error = Fault;

    fn try_from(form: Editor) -> Result<Self> {
        let (explanation, revision, preference, observed) = match form.prior {
            Some(mut detail) => {
                let explanation = std::mem::take(&mut detail.explanation);
                detail.repository = None;
                let data = match serde_json::to_string(&detail) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                (
                    explanation,
                    detail.revision.map(text),
                    detail.alert_version.map(text),
                    Some(data),
                )
            }
            None => (Vec::new(), None, None, None),
        };
        let s = form.schedule;
        let mut fields = HashMap::with_capacity(FIELDS.len());
        for (field, name) in FIELDS {
            fields.insert(name.into(), s.get(field).into());
        }
        Ok(Self {
            slot: text(Uuid::now_v7()),
            observed,
            explanation,
            identity: ItemRef {
                archive: text(form.key.archive),
                item: text(form.key.item),
                version: match form.base {
                    Some(v) => text(v),
                    None => String::new(),
                },
            },
            revision,
            preference,
            kind: form.creation.label().into(),
            status: format!("{:?}", form.item.status),
            title: form.item.title,
            purpose: form.purpose,
            note: form.note,
            tags: form.tags,
            parent: form.parent,
            due: form.date,
            icon: form.item.icon,
            accent: form.accent,
            categories: form.item.categories.into_iter().map(text).collect(),
            preset: s.preset.label().into(),
            fields,
            days: s.days,
            strong: s.strong,
            private_text: s.sensitive,
            enabled: s.enabled,
            quiet: s.quiet,
            defer: s.defer,
            follow: s.follow,
            last: s.last,
            clear_pauses: s.clear_pauses,
        })
    }
}

impl Composer {
    /// Preserve exceptions and pauses by applying only actual edits to the original Rust model.
    pub(crate) fn apply(mut self, mut form: Editor) -> Result<Editor> {
        let old = form.prior.as_deref();
        let key = match self.identity.key() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if form.key.archive != key.archive
            || form.base.is_some() && key.item != form.key.item
            || form.base.map(text).as_deref()
                != (!self.identity.version.is_empty()).then_some(self.identity.version.as_str())
            || old.and_then(|v| v.revision).map(text) != self.revision
            || old.and_then(|v| v.alert_version).map(text) != self.preference
        {
            return Err(Fault::Conflict);
        }
        let kind = match self.kind.as_str() {
            "Chore" => Creation::Chore,
            "Objective" => Creation::Objective,
            "Task" => Creation::Task,
            "Log" => Creation::Log,
            _ => return Err(Fault::Failed),
        };
        let status = match self.status.as_str() {
            "Open" => Status::Open,
            "Active" => Status::Active,
            "Blocked" => Status::Blocked,
            "Completed" => Status::Completed,
            _ => return Err(Fault::Failed),
        };
        form.key = key;
        form.item.id = key.item;
        if kind != form.creation {
            form.kind(kind);
        }
        if kind != Creation::Log {
            form.item.status = status;
        }
        form.item.title = self.title;
        form.item.icon = self.icon;
        form.purpose = self.purpose;
        form.note = self.note;
        form.tags = self.tags;
        form.parent = self.parent;
        form.date = self.due;
        form.accent = self.accent;
        let categories = match self
            .categories
            .iter()
            .map(|v| id(v))
            .collect::<Result<Vec<_>>>()
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        form.item.categories = categories;
        let schedule = &mut form.schedule;
        let Some(preset) = Preset::ALL.into_iter().find(|p| p.label() == self.preset) else {
            return Err(Fault::Failed);
        };
        if schedule.preset != preset {
            schedule.choose(preset);
        }
        for (field, name) in FIELDS {
            let Some(raw) = self.fields.remove(name) else {
                return Err(Fault::Failed);
            };
            if raw != schedule.get(field) {
                schedule.set(field, raw);
            }
        }
        if !self.fields.is_empty() {
            return Err(Fault::Failed);
        }
        schedule.changed |= self.days != schedule.days
            || self.follow != schedule.follow
            || self.last != schedule.last
            || self.clear_pauses;
        schedule.days = self.days;
        schedule.follow = self.follow;
        schedule.last = self.last;
        schedule.clear_pauses = self.clear_pauses;
        schedule.alerts_changed |= self.enabled != schedule.enabled
            || self.quiet != schedule.quiet
            || self.defer != schedule.defer
            || self.private_text != schedule.sensitive
            || self.strong != schedule.strong;
        schedule.enabled = self.enabled;
        schedule.quiet = self.quiet;
        schedule.defer = self.defer;
        schedule.sensitive = self.private_text;
        schedule.strong = self.strong;
        Ok(form)
    }
}
