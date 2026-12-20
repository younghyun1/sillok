//! Stable occurrence keys and frozen evidence for historical actions.

use jiff::{Timestamp, civil::DateTime};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The caller adds archive, series, immutable revision and optional member.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Nominal {
    Wall(DateTime),
    Ordinal(u64),
    After(Option<Uuid>),
}

/// One responsibility across all devices and transport retries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SlotKey {
    pub archive: Uuid,
    pub series: Uuid,
    pub revision: Uuid,
    pub nominal: Nominal,
    pub member: Option<Uuid>,
}

/// Accepted previous outcome for a completion-relative rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Anchor {
    pub action: Uuid,
    /// Actual completion time for Done, previous due time for Skip.
    pub at: Timestamp,
    pub closed: u32,
}

/// A past check-in keeps this evidence even when civil time rules change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slot {
    pub nominal: Nominal,
    pub wall: DateTime,
    pub when: Timestamp,
    pub offset_seconds: i32,
    pub adjusted: bool,
    pub moved: bool,
    pub paused: bool,
    pub skipped: bool,
}

impl Slot {
    /// Whether this is an opportunity before accounting for later actions.
    pub fn eligible(self) -> bool {
        !self.paused && !self.skipped
    }
}
