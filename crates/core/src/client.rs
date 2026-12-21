//! Typed local view models. IDs are stable across paging, editing and notification callbacks.

use crate::{
    action::Outcome,
    analytics::Summary,
    schedule::slot::{Slot, SlotKey},
    task::{Category, Change, Item, Plan, Reminder},
    view::View,
};
use jiff::{Timestamp, civil::Date};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// An item ID is scoped even if two legacy sources reused the same UUID.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Ref {
    pub archive: Uuid,
    pub item: Uuid,
}

/// A command reserves its identifier before it enters the helper queue.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mutation {
    pub id: Uuid,
    pub change: Change,
}

/// Paging, navigation and search share one bounded request.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pane {
    #[default]
    Today,
    Inbox,
    Upcoming,
    History,
    Journal,
    Trash,
    Insights,
    All,
    Search,
}

/// Extra scopes are explicit because searching old revisions is considerably more expensive.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchArea {
    #[default]
    Summary,
    Notes,
    History,
}

pub use crate::paging::{Activity, Cursor};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Query {
    pub pane: Pane,
    pub date: Date,
    pub zone: String,
    pub archive: Option<Uuid>,
    pub text: String,
    #[serde(default)]
    pub area: SearchArea,
    pub category: Option<Uuid>,
    pub view: Option<Ref>,
    pub parent: Option<Ref>,
    /// Restrict an inspector or history report to a single authorized item.
    #[serde(default)]
    pub only: Option<Ref>,
    pub after: Option<Cursor>,
    /// Opt in to exact page numbers for interactive lists. Cursor-only readers pay no count cost.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u32>,
    /// A missing outline keeps the original chronological list and cursor contract.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline: Option<crate::outline::Outline>,
    pub limit: u16,
}

/// Authority and slot information needed to render one actionable timeline entry.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Occasion {
    /// Default quantity from this rule revision, including when the next row uses another revision.
    #[serde(default = "crate::action::default_amount")]
    pub amount: u32,
    pub key: SlotKey,
    pub slot: Slot,
    pub outcome: Option<Outcome>,
    pub action: Option<Uuid>,
    pub actor: Option<Uuid>,
    pub actual: Option<Timestamp>,
    pub eligible: bool,
}

/// The page owns its labels. Rendering borrows them directly.
#[derive(Debug, Serialize, Deserialize)]
pub struct Card {
    /// Start of a page-local section. Never part of the keyset cursor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    pub key: Ref,
    pub version: Uuid,
    pub title: String,
    pub icon: String,
    pub accent: Option<u32>,
    pub due: Option<Date>,
    pub parent: Option<Uuid>,
    /// A bounded, authorized label for a parent outside the visible branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<crate::outline::Node>,
    /// Internal page boundary for Today. A deadline in a subtree can promote its root.
    #[serde(skip)]
    pub agenda_rank: Option<u8>,
    pub objective: bool,
    pub completed: bool,
    pub status: crate::task::Status,
    pub trashed: bool,
    pub recurring: bool,
    pub scheduled: bool,
    pub amount: u32,
    pub editable: bool,
    pub next: Option<Occasion>,
    pub updated: i64,
    pub alert: bool,
    pub muted: bool,
    /// Completions already committed for future slots. They do not count toward adherence yet.
    #[serde(default)]
    pub early: u64,
    pub summary: Summary,
}

impl Card {
    /// Number of check-ins shown on this row, including early completions.
    pub fn recorded(&self) -> u64 {
        self.summary.done.saturating_add(self.early)
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Page {
    /// Omitted by cursor-only callers, including background readers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pagination: Option<crate::paging::Pagination>,
    /// Present only for empty task lists. Activity and reports have their own views.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub empty: Option<Box<crate::empty::Message>>,
    /// A saved view can override this client's normal row density.
    #[serde(default)]
    pub compact: Option<bool>,
    /// Earliest wall-clock change, including rows outside the displayed timeline.
    pub refresh_ms: Option<i64>,
    pub travel: Option<Travel>,
    pub generation: i64,
    pub items: Vec<Card>,
    pub next: Option<Cursor>,
    pub pending: i64,
    pub conflicts: i64,
    pub last_sync: Option<i64>,
    pub destinations: i64,
    pub timeline: Vec<Tick>,
    pub condensed: bool,
}

/// A decision names the exact next slot seen in the preview. A late click cannot shift another rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Relocate {
    pub key: Ref,
    pub revision: Uuid,
    pub zone: String,
    pub next_ms: i64,
}

/// A system timezone change is a suggestion, never a background edit.
#[derive(Debug, Serialize, Deserialize)]
pub struct Travel {
    pub request: Relocate,
    pub title: String,
    pub previous: String,
    pub previous_ms: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Tick {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<Activity>,
    /// Derived from live rights and the winning action. Older pages default to read-only history.
    #[serde(default)]
    pub can_undo: bool,
    /// A currently completed task transition or winning check-in at its actual time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished: Option<Uuid>,
    pub key: Ref,
    pub when: Timestamp,
    pub planned: Option<Occasion>,
    pub label: String,
}

/// Editing uses observed versions to avoid replacing newer work silently.
#[derive(Debug, Serialize, Deserialize)]
pub struct Detail {
    /// Inspector-only lines, derived on demand from this device. Never part of a remote event.
    #[serde(default)]
    pub explanation: Vec<String>,
    pub archive: Uuid,
    pub version: Uuid,
    pub item: Item,
    pub created: i64,
    pub updated: i64,
    pub reason: Option<String>,
    pub repository: Option<String>,
    pub revision: Option<Uuid>,
    pub plan: Option<Plan>,
    pub alert_version: Option<Uuid>,
    pub reminder: Reminder,
    pub muted: bool,
    pub children: i64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Catalog {
    pub groups: Vec<(Uuid, Uuid, Category)>,
    pub views: Vec<(Uuid, Uuid, View)>,
}

/// A bounded history slice can be displayed without retaining entire event payloads.
#[derive(Debug, Serialize, Deserialize)]
pub struct Entry {
    pub id: Uuid,
    pub author: Uuid,
    pub at: Timestamp,
    pub label: String,
    pub conflict: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Day {
    pub date: Date,
    pub counts: Summary,
    pub work: u64,
}
/// Report slices are additive. Consumers discard a stale generation and start a new snapshot.
#[derive(Debug, Serialize, Deserialize)]
pub struct Report {
    /// Earliest wall-clock change, including rows outside the displayed timeline.
    pub refresh_ms: Option<i64>,
    pub generation: i64,
    pub next: Option<Cursor>,
    pub days: Vec<Day>,
    pub hours: Vec<Summary>,
    pub amounts: Vec<Quantity>,
    pub incomplete: bool,
    #[serde(default)]
    pub chores: crate::chores::Chores,
}

/// Values with incompatible dimensions or precision are never added.
#[derive(Debug, Serialize, Deserialize)]
pub struct Quantity {
    pub unit: String,
    pub scale: u8,
    pub amount: u64,
}

/// Only local explicit UI state can be kept across renderer shutdowns.
#[derive(Debug, Serialize, Deserialize)]
pub struct Draft {
    pub key: Ref,
    pub modified: i64,
    pub content: String,
}

/// Keyset selections carry the versions seen on screen, including the id of the new mutation.
#[derive(Debug, Copy, Clone, Serialize, Deserialize)]
pub struct Target {
    pub item: Uuid,
    pub base: Uuid,
    pub id: Uuid,
}

/// Bulk changes are limited to one archive and cannot carry arbitrary fields or operations.
#[derive(Debug, Copy, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum Patch {
    Status(crate::task::Status),
    Due(Option<Date>),
    Move(Option<Uuid>),
    Attach(Uuid),
    Detach(Uuid),
}
