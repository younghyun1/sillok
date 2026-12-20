//! Bounded, immutable native pages. Keep observed versions and exact nominal slots across swipes.
use crate::{
    error::{Fault, Result, id, optional},
    gate::Mobile,
    library::ItemRef,
};
use sillok::local::api::{Reply, Request};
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

#[derive(uniffi::Record)]
pub struct Agenda {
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
pub struct Moment {
    pub archive: String,
    pub item: String,
    pub when_ms: i64,
    pub label: String,
    pub slot: Option<Occurrence>,
}

#[derive(uniffi::Record)]
pub struct Occurrence {
    pub token: String,
    pub when_ms: i64,
    pub available: bool,
    pub status: String,
    pub recorded: bool,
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
        if !self.only.is_empty() && query.pane == Pane::Insights {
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
fn occasion(value: Option<Occasion>) -> Result<Option<Occurrence>> {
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
        _ => "Planned",
    };
    Ok(Some(Occurrence {
        token,
        when_ms: millis(slot.slot.when),
        available: slot.open(),
        status: status.into(),
        recorded: slot.action.is_some() && !matches!(slot.outcome, Some(Outcome::Undo)),
    }))
}

fn row(card: Card) -> Result<TaskRow> {
    let slot = match occasion(card.next) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(TaskRow {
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
        done: card.summary.done,
        missed: card.summary.missed,
    })
}

#[uniffi::export(async_runtime = "tokio")]
impl Mobile {
    /// One FFI round trip per page, including the adjacent timeline.
    pub async fn agenda(&self, browse: Browse) -> Result<Agenda> {
        let query = match browse.query() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let reply = match self.request(Request::Page(query)).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Reply::Page(page) = reply else {
            return Err(Fault::Failed);
        };
        let rows = match page.items.into_iter().map(row).collect::<Result<Vec<_>>>() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let cursor = match cursor(page.next) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut timeline = Vec::with_capacity(page.timeline.len());
        for tick in page.timeline {
            let slot = match occasion(tick.planned) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            timeline.push(Moment {
                archive: tick.key.archive.to_string(),
                item: tick.key.item.to_string(),
                when_ms: millis(tick.when),
                label: tick.label,
                slot,
            });
        }
        let travel = match page
            .travel
            .map(crate::travel::TravelPrompt::new)
            .transpose()
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Agenda {
            refresh_ms: page.refresh_ms,
            travel,
            generation: page.generation,
            rows,
            timeline,
            cursor,
            condensed: page.condensed,
            pending: page.pending,
            conflicts: page.conflicts,
            last_sync: page.last_sync,
        })
    }
}
