//! Review losing edits in their original archive without discarding evidence or
//! granting additional access. Acknowledgement clears this device's badge only.
use super::{items, ledger, profile::Vault};
use crate::error::SillokError as Error;
use jiff::Timestamp;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use sillok_core::{Error as Domain, action::Outcome, schedule::rule::Cadence, task::Change};
use uuid::Uuid;

#[derive(Debug, Serialize, Deserialize)]
pub struct Review {
    pub sequence: i64,
    pub archive: Uuid,
    pub name: String,
    pub operation: Uuid,
    pub mine: bool,
    pub at: Timestamp,
    pub item: Option<Uuid>,
    pub title: Option<String>,
    pub label: String,
    pub proposed: String,
}

impl Vault {
    /// Restrict every row to the active epoch. Archive names can repeat.
    pub fn conflicts(
        &self,
        archive: Option<Uuid>,
        before: Option<i64>,
    ) -> Result<Vec<Review>, Error> {
        let mut stmt=match self.conn.prepare_cached("SELECT review_sequence,archive_id,CASE WHEN member_account_id IS NULL THEN 'Removed list' ELSE archive_name END,ledger_id,ledger_author_id,
                ledger_recorded_ms,item_id,item_title,ledger_body,isolated_operation_id IS NOT NULL FROM review
            JOIN ledger ON ledger_sequence=review_sequence
            JOIN archive ON archive_id=review_archive_id
            LEFT JOIN isolated ON isolated_archive_id=archive_id AND isolated_operation_id=ledger_id
            LEFT JOIN member ON member_archive_id=archive_id AND member_epoch=archive_epoch AND member_account_id=?1
            LEFT JOIN item ON member_account_id IS NOT NULL AND item_archive_id=archive_id AND item_id=ledger_item_id
            WHERE (?2 IS NULL OR archive_id=?2) AND review_sequence<?3 AND (member_account_id IS NOT NULL OR
                (ledger_local AND ledger_author_id=?1 AND isolated_operation_id IS NOT NULL AND archive_kind='shared'))
            ORDER BY review_sequence DESC LIMIT 20") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let bound = match before {
            Some(value) => value,
            None => i64::MAX,
        };
        let mut rows = match stmt.query(params![self.account, archive, bound]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut result = Vec::new();
        loop {
            let next = match rows.next() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let row = match next {
                Some(value) => value,
                None => break,
            };
            let (sequence, archive, name, operation, author, ms, item, title, raw, unsent) =
                match <(
                    i64,
                    Uuid,
                    String,
                    Uuid,
                    Uuid,
                    i64,
                    Option<Uuid>,
                    Option<String>,
                    Vec<u8>,
                    bool,
                )>::try_from(row)
                {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
            let event = match ledger::decode(&raw) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let at = match Timestamp::from_millisecond(ms) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            result.push(Review {
                sequence,
                archive,
                name,
                operation,
                mine: author == self.account,
                at,
                item,
                title,
                label: if unsent {
                    format!("Unsent · {}", ledger::label(&event.change))
                } else {
                    ledger::label(&event.change).into()
                },
                proposed: describe(&event.change),
            });
        }
        Ok(result)
    }

    /// Never upload a review receipt or reapply an old schedule. Invalidate only
    /// after membership and the still-pending operation are both checked.
    pub fn acknowledge(
        &mut self,
        archive: Uuid,
        operation: Uuid,
        now: Timestamp,
    ) -> Result<i64, Error> {
        let tx = match self.conn.transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let cleared = match tx.execute(
            "DELETE FROM review WHERE review_archive_id=?1 AND review_operation_id=?2 AND (
            EXISTS(SELECT 1 FROM member JOIN archive ON archive_id=member_archive_id AND archive_epoch=member_epoch
            WHERE archive_id=?1 AND member_account_id=?3)
            OR EXISTS(SELECT 1 FROM isolated JOIN ledger ON ledger_archive_id=isolated_archive_id AND ledger_id=isolated_operation_id
            JOIN archive ON archive_id=ledger_archive_id WHERE isolated_archive_id=?1 AND isolated_operation_id=?2 AND archive_kind='shared'
            AND ledger_author_id=?3 AND ledger_local))",
            params![archive, operation,self.account],
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if cleared != 1 {
            return Err(Domain::Conflict.into());
        }
        match ledger::finish(&tx, archive, operation, None, now, false) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        self.generation()
    }
}

/// Present a change as user-visible content. Do not expose a raw protocol
/// object, another account's routing information or application credentials.
pub(super) fn describe(change: &Change) -> String {
    match change {
        Change::Save { item, .. } => {
            let mut result = format!("{} · {}", item.title, items::status(item.status));
            for value in [&item.purpose, &item.note].into_iter().flatten() {
                result.push('\n');
                result.push_str(value);
            }
            if let Some(date) = item.due {
                result.push_str(&format!("\nDue {date}"));
            }
            if !item.tags.is_empty() {
                result.push('\n');
                result.push_str(&item.tags.join(", "));
            }
            result
        }
        Change::Trash { reason, .. } => format!("Move to Trash · {reason}"),
        Change::Restore { .. } => "Restore this task".into(),
        Change::Schedule { plan: None, .. } => "Stop repeating".into(),
        Change::Schedule {
            plan: Some(plan), ..
        } => {
            let cadence = match &plan.rule.cadence {
                Cadence::Once => "One reminder".into(),
                Cadence::Interval { minutes, .. } | Cadence::After { minutes } => format!(
                    "{minutes} minutes{}",
                    if matches!(plan.rule.cadence, Cadence::After { .. }) {
                        " after completion"
                    } else {
                        " apart"
                    }
                ),
                Cadence::Local { minutes, .. } => {
                    format!("Every {minutes} minutes during selected hours")
                }
                Cadence::Goal { target, .. } => format!("Target of {target}"),
                Cadence::Calendar { every, pattern, .. } => {
                    use sillok_core::schedule::rule::Pattern;
                    let unit = match pattern {
                        Pattern::Daily => "day",
                        Pattern::Weekly { .. } => "week",
                        Pattern::Monthly { .. } | Pattern::LastWeekday => "month",
                        Pattern::Yearly { .. } => "year",
                    };
                    if *every == 1 {
                        format!("Every {unit}")
                    } else {
                        format!("Every {every} {unit}s")
                    }
                }
            };
            format!("{cadence} · {} · {}", plan.rule.start, plan.rule.zone)
        }
        Change::Remind { settings, .. } => {
            if !settings.enabled {
                "Turn reminders off".into()
            } else if settings.strong {
                "Use stronger alarms".into()
            } else {
                "Turn notifications on".into()
            }
        }
        Change::Act { action } => {
            let what = match action.outcome {
                Outcome::Done { amount } => format!("Done × {amount}"),
                Outcome::Skip => "Skip".into(),
                Outcome::Undo => "Undo".into(),
                Outcome::Snooze { until } => format!("Snooze until {until}"),
            };
            format!("{what} · scheduled for {}", action.slot.when)
        }
        Change::Group { category, .. } => format!("Category · {}", category.name.as_ref()),
        Change::Ungroup { .. } => "Remove category".into(),
        Change::Filter { view, .. } => format!("Saved view · {}", view.name.as_ref()),
        Change::Forget { .. } => "Remove saved view".into(),
        Change::Legacy { .. } => "Imported Work entry".into(),
    }
}
