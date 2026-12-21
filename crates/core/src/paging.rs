//! Local page boundaries. A task continuation cannot be confused with an operation.

use crate::client::{Pane, Query, Ref, SearchArea};
use jiff::civil::Date;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

impl Query {
    /// The first fetch is a small, bounded viewport.
    pub fn today(date: Date, zone: String) -> Self {
        Self {
            pane: Pane::Today,
            date,
            zone,
            archive: None,
            text: String::new(),
            area: SearchArea::Summary,
            category: None,
            view: None,
            parent: None,
            only: None,
            after: None,
            number: None,
            outline: None,
            limit: 48,
        }
    }
}

/// A count and a clamped, one-based position for the exact selection used to read the rows.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pagination {
    pub number: u32,
    pub pages: u32,
    pub total: u32,
}

impl Pagination {
    /// An empty result keeps a single disabled page. Removing the last item returns to the new end.
    pub fn new(total: u32, size: u16, requested: u32) -> Self {
        let pages = total.div_ceil(u32::from(size.max(1))).max(1);
        Self {
            number: requested.clamp(1, pages),
            pages,
            total,
        }
    }

    /// Stable-width window, including when the active page is near an edge.
    pub fn window(self, slots: u32) -> std::ops::RangeInclusive<u32> {
        let width = slots.clamp(1, self.pages.max(1));
        let first = self
            .number
            .saturating_sub(width / 2)
            .clamp(1, self.pages.saturating_sub(width) + 1);
        first..=first + (width - 1)
    }
}

/// Task pages retain their existing serialized shape. An activity key points to
/// an operation, so repeated changes to the same item are distinct.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Cursor {
    Item {
        #[serde(default)]
        lane: u8,
        updated: i64,
        key: Ref,
    },
    Activity {
        at: i64,
        operation: Uuid,
        archive: Uuid,
    },
}

/// Journal metadata is emitted only for the on-demand history view.
/// The version belongs to the current item, while the operation identifies this event.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Activity {
    pub operation: Uuid,
    pub author: Uuid,
    pub version: Uuid,
    pub conflict: bool,
}

#[cfg(test)]
mod tests {
    use super::Pagination;

    #[test]
    fn page_window_fits_both_ends_and_handles_empty_and_maximum_counts() {
        let first = Pagination::new(14_729, 16, 0);
        assert_eq!(first.pages, 921);
        assert_eq!(first.window(5), 1..=5);
        assert_eq!(Pagination::new(14_729, 16, 917).window(5), 915..=919);
        assert_eq!(Pagination::new(14_729, 16, u32::MAX).window(5), 917..=921);
        assert_eq!(Pagination::new(0, 16, 88).window(7), 1..=1);
        assert_eq!(
            Pagination::new(u32::MAX, 1, u32::MAX).window(3),
            u32::MAX - 2..=u32::MAX
        );
    }
}
