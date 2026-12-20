//! Archive-scoped tasks and the small mutation vocabulary shared between clients.

use crate::{
    Error, Result,
    action::Action,
    policy::{Assignment, Class},
    schedule::rule::{Hours, Rule},
    view::View,
};
use jiff::{Timestamp, civil::Date};
use nutype::nutype;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Display names always have one visible, bounded label.
#[nutype(
    sanitize(trim),
    validate(not_empty, len_char_max = 96),
    derive(Debug, Clone, PartialEq, Eq, AsRef, Display, Serialize, Deserialize)
)]
pub struct Label(String);

/// A task, or an objective that can itself have a parent objective.
#[derive(Debug, Copy, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Objective,
    #[default]
    Task,
}

/// The trash flag is orthogonal to status, making restore lossless.
#[derive(Debug, Copy, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    #[default]
    Open,
    Active,
    Blocked,
    Completed,
}

/// A category name or decoration can change without changing any task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    pub id: Uuid,
    pub name: Label,
    pub parent: Option<Uuid>,
    pub icon: String,
    pub accent: Option<u32>,
    pub position: i32,
}

/// All editable fields of a task. Archive, creation metadata and history are immutable.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Item {
    pub id: Uuid,
    pub kind: Kind,
    pub title: String,
    pub purpose: Option<String>,
    pub note: Option<String>,
    pub status: Status,
    pub parent: Option<Uuid>,
    pub due: Option<Date>,
    pub tags: Vec<String>,
    pub categories: Vec<Uuid>,
    pub icon: String,
    pub accent: Option<u32>,
}

impl Item {
    /// Check the same bounds before local append and remote replay.
    pub fn validate(&self) -> Result<()> {
        if self.id.is_nil()
            || self.parent == Some(self.id)
            || !valid(&self.title, 4096)
            || self.purpose.as_deref().is_some_and(|s| !valid(s, 2048))
            || self.note.as_deref().is_some_and(|s| !valid(s, 2048))
            || self.icon.chars().count() > 16
            || self.accent.is_some_and(|n| n > 0xffffff)
        {
            return Err(Error::Invalid("task fields"));
        }
        if self.categories.len() > 32
            || self.tags.len() > 32
            || !distinct(&self.categories)
            || !distinct(&self.tags)
            || self
                .tags
                .iter()
                .any(|t| !valid(t, 96) || t.contains(',') || t.chars().any(char::is_whitespace))
        {
            return Err(Error::Invalid("tags or categories"));
        }
        Ok(())
    }
}

/// No NULs, hidden empty titles or silent truncation across APIs.
pub fn valid(text: &str, limit: usize) -> bool {
    !text.trim().is_empty() && !text.contains('\0') && text.chars().count() <= limit
}

/// Inputs have a small fixed cap, so avoid allocating a set per task.
fn distinct<T: Eq>(values: &[T]) -> bool {
    values
        .iter()
        .enumerate()
        .all(|(i, value)| !values[..i].contains(value))
}

/// Amounts are stored in units of 10^-scale, with an exact per-check-in default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Measure {
    pub unit: Label,
    pub scale: u8,
    pub amount: u32,
}

/// Current reminder preferences are independent of the occurrence key.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Reminder {
    pub enabled: bool,
    pub strong: bool,
    pub sensitive: bool,
    pub quiet: Option<Hours>,
    pub defer: bool,
}

/// The boundary is an instant, even for a future zone change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub rule: Rule,
    pub assignment: Assignment,
    pub measure: Option<Measure>,
    pub from: Timestamp,
    pub follow_device: Option<Uuid>,
}

impl Plan {
    /// Shared schedules remain in one named zone.
    pub fn validate(&self, shared: bool) -> Result<()> {
        if shared && self.follow_device.is_some()
            || self
                .measure
                .as_ref()
                .is_some_and(|m| m.scale > 6 || !(1..=1_000_000).contains(&m.amount))
        {
            return Err(Error::Invalid("schedule settings"));
        }
        match self.rule.first() {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(())
    }
}

/// Preserve the original activity time when the Work clock has to advance
/// beyond a concurrent edit. Only the writer knows whether the parent changed.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkStamp {
    pub at: Timestamp,
    pub moved: bool,
}

/// The event identity is also the idempotency key. All references are local to its archive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub id: Uuid,
    pub archive: Uuid,
    pub author: Uuid,
    pub recorded: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<WorkStamp>,
    pub change: Change,
}

/// One observed revision per edited object. Terminal outcomes use the immutable slot revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type", deny_unknown_fields)]
pub enum Change {
    Save {
        base: Option<Uuid>,
        item: Box<Item>,
    },
    Trash {
        base: Uuid,
        item: Uuid,
        reason: String,
    },
    Restore {
        base: Uuid,
        item: Uuid,
        confirm_reminders: bool,
    },
    Schedule {
        base: Option<Uuid>,
        item: Uuid,
        plan: Option<Box<Plan>>,
    },
    Remind {
        base: Option<Uuid>,
        /// Other concurrent preferences known to the writer. Never include
        /// pre-admission references in a current-state invitation.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        seen: Vec<Uuid>,
        item: Uuid,
        settings: Reminder,
    },
    Act {
        action: Box<Action>,
    },
    Group {
        base: Option<Uuid>,
        category: Category,
    },
    Ungroup {
        base: Uuid,
        category: Uuid,
    },
    Filter {
        base: Option<Uuid>,
        view: View,
    },
    Forget {
        base: Uuid,
        view: Uuid,
    },
    /// Original private work bytes. Never admitted to a shared archive.
    Legacy {
        canonical: String,
    },
}

impl Change {
    /// The client compares this to the authenticated routing header after decryption.
    pub fn class(&self) -> Class {
        match self {
            Self::Act { .. } => Class::Outcome,
            Self::Save { .. }
            | Self::Trash { .. }
            | Self::Restore { .. }
            | Self::Schedule { .. }
            | Self::Remind { .. }
            | Self::Group { .. }
            | Self::Ungroup { .. }
            | Self::Filter { .. }
            | Self::Forget { .. }
            | Self::Legacy { .. } => Class::Edit,
        }
    }

    /// Primary item, if the mutation has one.
    pub fn item(&self) -> Option<Uuid> {
        match self {
            Self::Save { item, .. } => Some(item.id),
            Self::Trash { item, .. }
            | Self::Restore { item, .. }
            | Self::Schedule { item, .. }
            | Self::Remind { item, .. } => Some(*item),
            Self::Act { action } => Some(action.key.series),
            Self::Group { .. }
            | Self::Ungroup { .. }
            | Self::Filter { .. }
            | Self::Forget { .. }
            | Self::Legacy { .. } => None,
        }
    }

    /// Anyone should see a dismissal promptly.
    pub fn urgent(&self) -> bool {
        matches!(
            self,
            Self::Act { .. } | Self::Remind { .. } | Self::Trash { .. } | Self::Schedule { .. }
        )
    }
}
