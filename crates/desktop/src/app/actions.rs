//! One intent per user action. Repeating items close a nominal time, never the whole series.

use super::{
    events::{Action, Bulk, Message, Panel},
    jobs::Write,
    model::App,
};
use iced::Task;
use jiff::{SignedDuration, Timestamp};
use sillok::local::api::Request;
use sillok_core::{
    action::Outcome,
    client::{Occasion, Patch, Ref, Target},
    task::{Change, Status},
};
use sillok_forms::{mutations::change, parse};
use uuid::Uuid;

impl App {
    /// Toggle ordinary tasks through a version-checked patch. Chores always need an exact slot.
    pub fn toggle(&mut self, key: Ref, action: Action) -> Task<Message> {
        let card = match self.card(key) {
            Some(v) => v,
            None => return Task::none(),
        };
        if card.scheduled {
            return match card.next {
                Some(slot) => self.occasion(key, slot, action),
                None => self.fail("Open a day with a scheduled time to check in."),
            };
        }
        if !card.editable || card.trashed {
            return self.fail("This item is read-only.");
        }
        let id = Uuid::now_v7();
        let target = Target {
            item: key.item,
            base: card.version,
            id,
        };
        let after = if card.completed {
            Status::Open
        } else {
            Status::Completed
        };
        let undo = Some(Request::Patch {
            archive: key.archive,
            targets: vec![Target {
                item: key.item,
                base: id,
                id: Uuid::now_v7(),
            }],
            action: Patch::Status(card.status),
        });
        let write = Write {
            key: Some(key),
            label: if card.completed {
                "Reopened"
            } else {
                "Completed"
            },
            undo,
            animate: !card.completed,
            close: false,
        };
        self.write(
            Request::Patch {
                archive: key.archive,
                targets: vec![target],
                action: Patch::Status(after),
            },
            write,
        )
    }

    /// The view captures the immutable occurrence. A new page cannot redirect a stale click.
    pub fn slot(&mut self, slot: Occasion, action: Action) -> Task<Message> {
        self.occasion(
            Ref {
                archive: slot.key.archive,
                item: slot.key.series,
            },
            slot,
            action,
        )
    }

    /// Key, assignment, actor and outcomes are reverified in the helper.
    fn occasion(&mut self, key: Ref, slot: Occasion, action: Action) -> Task<Message> {
        if !slot.eligible || !slot.slot.eligible() {
            return self.fail("This occurrence is unavailable.");
        }
        if !slot.open() && action != Action::Undo {
            return self.fail("This time was already recorded. Undo it to make a correction.");
        }
        let (outcome, label) = match action {
            Action::Done => {
                let mut amount = match self.card(key) {
                    Some(c) => c.amount,
                    None => 1,
                };
                if let Some(form) = self
                    .editor
                    .as_ref()
                    .filter(|e| e.key == key && !e.quantity.trim().is_empty())
                {
                    amount = match form.quantity.trim().parse() {
                        Ok(n) if (1..=1_000_000).contains(&n) => n,
                        _ => return self.fail("Enter 1 to 1,000,000 scaled units."),
                    };
                }
                (Outcome::Done { amount }, "Recorded")
            }
            Action::Skip => (Outcome::Skip, "Skipped once"),
            Action::Snooze(minutes) => {
                let start = Timestamp::now().max(slot.slot.when);
                let until = match start.checked_add(SignedDuration::from_mins(i64::from(minutes))) {
                    Ok(v) => v,
                    Err(_) => return self.fail("Choose a shorter snooze."),
                };
                (Outcome::Snooze { until }, "Snoozed")
            }
            Action::Undo => (Outcome::Undo, "Undone"),
        };
        let id = Uuid::now_v7();
        let undo = if action == Action::Undo {
            None
        } else {
            Some(Request::Act {
                id: Uuid::now_v7(),
                occasion: Box::new(slot),
                outcome: Outcome::Undo,
                supersedes: Some(id),
            })
        };
        let request = Request::Act {
            id,
            occasion: Box::new(slot),
            outcome,
            supersedes: if action == Action::Undo {
                slot.action
            } else {
                None
            },
        };
        let write = Write {
            key: Some(key),
            label,
            undo,
            close: false,
            animate: action == Action::Done,
        };
        self.write(request, write)
    }

    /// Archive edits preserve the observed version and leave scheduled alerts off on restore.
    pub fn trash(&mut self, restore: bool) -> Task<Message> {
        let form = match &self.editor {
            Some(value) => value,
            None => return Task::none(),
        };
        if !restore && self.panel != Panel::ConfirmDelete {
            self.panel = Panel::ConfirmDelete;
            return Task::none();
        }
        let key = form.key;
        let base = match form.base {
            Some(value) => value,
            None => return self.discard(),
        };
        let item = key.item;
        let entry = if restore {
            Change::Restore {
                base,
                item,
                confirm_reminders: false,
            }
        } else {
            if form.reason.trim().is_empty() {
                return self.fail("Give a reason for moving this item to Trash.");
            }
            Change::Trash {
                base,
                item,
                reason: form.reason.trim().to_string(),
            }
        };
        let mutation = change(entry);
        let undo = if restore {
            None
        } else {
            Some(Request::Save {
                archive: key.archive,
                mutations: vec![change(Change::Restore {
                    base: mutation.id,
                    item,
                    confirm_reminders: false,
                })],
            })
        };
        let write = Write {
            key: Some(key),
            label: if restore {
                "Restored without reminders"
            } else {
                "Moved to Trash"
            },
            undo,
            close: true,
            animate: false,
        };
        self.write(
            Request::Save {
                archive: key.archive,
                mutations: vec![mutation],
            },
            write,
        )
    }

    /// Batch edits are allowed only on the explicitly visible selection in one archive.
    pub fn batch(&mut self, command: Bulk) -> Task<Message> {
        let archive = match self.bulk.first() {
            Some(value) => value.archive,
            None => return Task::none(),
        };
        let mut targets = Vec::with_capacity(self.bulk.len());
        for key in &self.bulk {
            let card = match self.card(*key) {
                Some(value) if value.editable && !value.trashed && key.archive == archive => value,
                _ => return self.fail("Select editable items in a single archive."),
            };
            if card.scheduled && matches!(command, Bulk::Complete) {
                return self.fail("Check chores off at their scheduled times.");
            }
            targets.push(Target {
                item: key.item,
                id: Uuid::now_v7(),
                base: card.version,
            });
        }
        let action = match command {
            Bulk::Trash => {
                let mutations = targets
                    .into_iter()
                    .map(|t| {
                        change(Change::Trash {
                            base: t.base,
                            item: t.item,
                            reason: "Removed from selection".into(),
                        })
                    })
                    .collect();
                return self.write(
                    Request::Save { archive, mutations },
                    Write::simple("Selection moved to Trash"),
                );
            }
            Bulk::Due => match parse::optional(&self.bulk_date, "Use YYYY-MM-DD.") {
                Ok(value) => Patch::Due(value),
                Err(message) => return self.fail(message),
            },
            Bulk::Complete => Patch::Status(Status::Completed),
            Bulk::Attach(id) => Patch::Attach(id),
            Bulk::Move(id) => Patch::Move(id),
        };
        self.write(
            Request::Patch {
                archive,
                targets,
                action,
            },
            Write::simple("Selection updated"),
        )
    }
}
