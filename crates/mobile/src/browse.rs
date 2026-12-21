//! Bounded, immutable native pages. Keep observed versions and exact nominal slots across swipes.
use crate::{
    error::{Fault, Result, id, optional},
    library::ItemRef,
};
use sillok_core::{
    action::Outcome,
    client::{Card, Cursor, Occasion, Pane, Query, Ref},
    schedule::clock::millis,
};
use sillok_forms::parse::parse;

#[derive(uniffi::Enum)]
pub enum PaneKind {
    Today,
    All,
    Inbox,
    Upcoming,
    History,
    Journal,
    Trash,
    Insights,
}

#[derive(uniffi::Record)]
pub struct Browse {
    pub section: PaneKind,
    pub date: String,
    pub zone: String,
    pub search: String,
    pub area: crate::search::SearchScope,
    pub archive: String,
    pub category: String,
    pub view_archive: String,
    pub view: String,
    pub parent: String,
    pub only: String,
    pub cursor: Option<String>,
}

/// Copy for a finished day, a filtered search or another bounded scan.
#[derive(uniffi::Record)]
pub struct EmptyList {
    pub title: String,
    pub detail: String,
}

#[derive(uniffi::Record)]
pub struct Agenda {
    pub empty: Option<EmptyList>,
    pub compact: bool,
    pub refresh_ms: Option<i64>,
    pub travel: Option<crate::travel::TravelPrompt>,
    pub generation: i64,
    pub rows: Vec<TaskRow>,
    pub timeline: Vec<Moment>,
    pub cursor: Option<String>,
    pub condensed: bool,
    pub pending: i64,
    pub conflicts: i64,
    pub last_sync: Option<i64>,
}

#[derive(uniffi::Record)]
pub struct TaskRow {
    pub section: Option<String>,
    pub identity: ItemRef,
    pub title: String,
    pub icon: String,
    pub accent: Option<u32>,
    pub due: Option<String>,
    pub objective: bool,
    pub completed: bool,
    pub status: String,
    pub trashed: bool,
    pub scheduled: bool,
    pub editable: bool,
    pub amount: u32,
    pub slot: Option<Occurrence>,
    pub muted: bool,
    pub alert: bool,
    pub updated: i64,
    pub done: u64,
    pub missed: u64,
}

#[derive(uniffi::Record)]
pub struct Activity {
    pub operation: String,
    pub author: String,
    pub version: String,
    pub conflict: bool,
}

#[derive(uniffi::Record)]
pub struct Moment {
    pub activity: Option<Activity>,
    pub can_undo: bool,
    pub actual_ms: Option<i64>,
    pub finished: Option<String>,
    pub archive: String,
    pub item: String,
    pub when_ms: i64,
    pub label: String,
    pub slot: Option<Occurrence>,
}

#[derive(uniffi::Record)]
pub struct Occurrence {
    pub amount: u32,
    pub token: String,
    pub when_ms: i64,
    pub available: bool,
    pub status: String,
}

impl Browse {
    /// The native calendar supplies the IANA zone. UTC offsets cannot identify future wall times.
    pub(crate) fn query(self) -> Result<Query> {
        let date = match parse(&self.date, "Choose a date.") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut query = Query::today(date, self.zone);
        query.text = self.search;
        query.area = self.area.into();
        query.pane = match self.section {
            PaneKind::Today => Pane::Today,
            PaneKind::All => Pane::All,
            PaneKind::Inbox => Pane::Inbox,
            PaneKind::Upcoming => Pane::Upcoming,
            PaneKind::History => Pane::History,
            PaneKind::Journal => Pane::Journal,
            PaneKind::Trash => Pane::Trash,
            PaneKind::Insights => Pane::Insights,
        };
        let archive = match optional(&self.archive) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let category = match optional(&self.category) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        query.archive = archive;
        query.category = category;
        // Drilling into a date must never show actions for a different chore.
        if !self.only.is_empty() && matches!(query.pane, Pane::Insights | Pane::Today) {
            let archive = match id(&self.archive) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let item = match id(&self.only) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            query.only = Some(Ref { archive, item });
        }
        if !self.view.is_empty() {
            let archive = match id(&self.view_archive) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let item = match id(&self.view) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            query.view = Some(Ref { archive, item });
        }
        if !self.parent.is_empty() {
            let archive = match id(&self.archive) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let item = match id(&self.parent) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            query.parent = Some(Ref { archive, item });
        }
        if let Some(raw) = self.cursor {
            if raw.len() > 512 {
                return Err(Fault::Failed);
            }
            let value = match serde_json::from_str(&raw) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            query.after = Some(value);
        }
        Ok(query)
    }
}

pub(crate) fn cursor(value: Option<Cursor>) -> Result<Option<String>> {
    match value {
        Some(key) => {
            let encoded = match serde_json::to_string(&key) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            Ok(Some(encoded))
        }
        None => Ok(None),
    }
}

/// The native client treats the token as opaque. The vault revalidates the assignment and rule.
pub(super) fn occasion(value: Option<Occasion>) -> Result<Option<Occurrence>> {
    let Some(slot) = value else {
        return Ok(None);
    };
    let token = match serde_json::to_string(&slot) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let status = match slot.outcome {
        Some(Outcome::Done { .. }) => "Done",
        Some(Outcome::Skip) => "Skipped",
        Some(Outcome::Snooze { .. }) => "Snoozed",
        _ if slot.slot.paused => "Paused",
        _ if slot.slot.skipped => "Skipped",
        _ if slot.slot.adjusted => "Clock change",
        _ => "Planned",
    };
    Ok(Some(Occurrence {
        amount: slot.amount,
        token,
        when_ms: millis(slot.list_time()),
        available: slot.open(),
        status: status.into(),
    }))
}

/// Preserve the original section marker with the native row.
pub(super) fn row(card: Card) -> Result<TaskRow> {
    let done = card.recorded();
    let slot = match occasion(card.next) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(TaskRow {
        section: card.section,
        identity: ItemRef {
            archive: card.key.archive.to_string(),
            item: card.key.item.to_string(),
            version: card.version.to_string(),
        },
        title: card.title,
        icon: card.icon,
        accent: card.accent,
        due: card.due.map(|d| d.to_string()),
        objective: card.objective,
        completed: card.completed,
        status: format!("{:?}", card.status),
        trashed: card.trashed,
        scheduled: card.scheduled,
        editable: card.editable,
        amount: card.amount,
        slot,
        muted: card.muted,
        alert: card.alert,
        updated: card.updated,
        done,
        missed: card.summary.missed,
    })
}
