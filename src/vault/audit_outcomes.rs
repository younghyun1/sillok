//! Replay each opportunity independently in index order, retaining only
//! its bounded correction history. Detached chains stay available for review.
use super::{evidence, integrity::invalid, ledger};
use crate::error::SillokError as Error;
use rusqlite::Connection;
use sillok_core::{
    action::{self, Action, MAX_ACTIONS, Outcome},
    schedule::{clock::millis, slot::Nominal},
    task::Change,
};
use uuid::Uuid;

#[derive(Default)]
struct Group {
    actions: Vec<Action>,
    winner: Option<(Uuid, i64)>,
    goal: bool,
    detached: bool,
}

impl Group {
    /// Only a reviewed, orphaned completion-relative chain or retired
    /// schedule may omit a winner that would otherwise still count.
    fn check(&self, account: Uuid) -> Result<(), Error> {
        let rebuilt = match action::replay(&self.actions, account) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let expected = rebuilt.winner.map(|action| {
            let units = match (self.goal, action.outcome) {
                (true, _) => rebuilt.total as i64,
                (_, Outcome::Done { amount }) => i64::from(amount),
                _ => 0,
            };
            (action.id, units)
        });
        if expected != self.winner && !(self.detached && self.winner.is_none()) {
            return Err(invalid());
        }
        Ok(())
    }
}

/// The stored winner is local to the account when it represents a snooze.
pub(super) fn verify(conn: &Connection, account: Uuid) -> Result<(), Error> {
    let mut scan=match conn.prepare("SELECT outcome_archive_id,outcome_revision,outcome_slot,outcome_id,outcome_member,
        outcome_amount,outcome_due_ms,outcome_actual_ms,outcome_closed,outcome_snoozed_ms,outcome_winner,
        schedule_frequency='goal',schedule_active,ledger_conflict,ledger_body
        FROM outcome INDEXED BY outcome_slot_idx
        CROSS JOIN schedule ON schedule_archive_id=outcome_archive_id AND schedule_revision=outcome_revision
        CROSS JOIN ledger ON ledger_archive_id=outcome_archive_id AND ledger_id=outcome_id
        ORDER BY outcome_archive_id,outcome_revision,outcome_slot,outcome_id") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match scan.query([]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut group = Group::default();
    loop {
        let next = match rows.next() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let Some(row) = next else {
            return group.check(account);
        };
        let (
            archive,
            revision,
            slot,
            id,
            member,
            amount,
            due,
            actual,
            closed,
            until,
            winner,
            goal,
            active,
            conflict,
            data,
        ) = match <(
            Uuid,
            Uuid,
            Vec<u8>,
            Uuid,
            Uuid,
            i64,
            i64,
            i64,
            bool,
            Option<i64>,
            bool,
            bool,
            bool,
            bool,
            Vec<u8>,
        )>::try_from(row)
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let event = match ledger::decode(&data) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Change::Act { action } = event.change else {
            return Err(invalid());
        };
        let key = action.key;
        let encoded = match evidence::encode(&key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let series = evidence::Series::new(archive, revision, key.member);
        let snooze = match action.outcome {
            Outcome::Snooze { until } => Some(millis(until)),
            _ => None,
        };
        if key.archive != archive
            || key.revision != revision
            || encoded != slot
            || series.member != member
            || id != action.id
            || event.author != action.actor
            || due != millis(action.slot.when)
            || actual != millis(action.at)
            || closed != matches!(action.outcome, Outcome::Done { .. } | Outcome::Skip)
            || until != snooze
        {
            return Err(invalid());
        }
        if group.actions.first().is_some_and(|first| first.key != key) {
            match group.check(account) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            group.actions.clear();
            group.winner = None;
            group.detached = false;
        }
        if group.actions.len() >= MAX_ACTIONS {
            return Err(invalid());
        }
        group.goal = goal;
        group.detached |= !active || conflict && matches!(key.nominal, Nominal::After(_));
        group.actions.push(*action);
        if winner && group.winner.replace((id, amount)).is_some() {
            return Err(invalid());
        }
    }
}
