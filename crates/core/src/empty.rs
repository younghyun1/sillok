//! One interpretation of an empty task page for all clients.
use crate::client::{Pane, Query};
use serde::{Deserialize, Serialize};

/// Keep the hint in the same local snapshot as the task rows and completion history.
#[derive(Debug, Serialize, Deserialize)]
pub struct Message {
    pub title: String,
    pub detail: String,
    pub offer_creation: bool,
}

impl Message {
    /// An empty scan window can still have a continuation or a list of completed items.
    pub fn for_page(query: &Query, more: bool, completed: bool) -> Self {
        let filtered = query.view.is_some()
            || query.category.is_some()
            || query.parent.is_some()
            || query.only.is_some()
            || !query.text.is_empty();
        let (title, detail) = if more {
            (
                "No matches on this page",
                "Continue to the next page to check more items.",
            )
        } else if query.after.is_some() {
            ("End of results", "Go back to see the earlier items.")
        } else if query.pane == Pane::Today && completed {
            ("No open items", "Review completed work below.")
        } else if filtered || query.pane == Pane::Search {
            ("No matches", "Try a different search or clear the filter.")
        } else {
            match query.pane {
                Pane::Trash => ("Trash is empty", "Removed tasks can be restored here."),
                Pane::History | Pane::All => {
                    ("No items yet", "Add a task or a repeating reminder.")
                }
                Pane::Upcoming => (
                    "Nothing scheduled",
                    "Add a due date or a repeating chore to plan ahead.",
                ),
                Pane::Inbox => (
                    "Inbox is clear",
                    "Tasks without dates or schedules appear here.",
                ),
                _ => ("A clear day", "Add a task or set up a repeating reminder."),
            }
        };
        Self {
            title: title.into(),
            detail: detail.into(),
            offer_creation: !more
                && query.after.is_none()
                && !filtered
                && !matches!(
                    query.pane,
                    Pane::Search | Pane::Trash | Pane::History | Pane::Insights | Pane::Journal
                ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    /// A completed task is still available below the list. Never claim an entire day is
    /// clear when the bounded scan needs another page.
    #[test]
    fn distinguish_completed_work_filters_and_partial_scans() {
        let mut query = Query::today(date(2026, 12, 20), "UTC".into());
        assert_eq!(
            Message::for_page(&query, false, true).title,
            "No open items"
        );
        assert_eq!(Message::for_page(&query, false, false).title, "A clear day");
        let partial = Message::for_page(&query, true, true);
        assert_eq!(partial.title, "No matches on this page");
        assert!(!partial.offer_creation);
        query.text.push_str("meeting");
        assert_eq!(Message::for_page(&query, false, false).title, "No matches");
        assert!(!Message::for_page(&query, false, true).offer_creation);
        query.text.clear();
        query.pane = Pane::Trash;
        let trash = Message::for_page(&query, false, false);
        assert_eq!(trash.title, "Trash is empty");
        assert!(!trash.offer_creation);
    }
}
