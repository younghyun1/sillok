//! Accept one signed check-in and replace only its derived winner.

use super::{
    commit::Session,
    evidence::{self, Series},
    plans,
    profile::Vault,
};
use crate::error::SillokError as Error;
use jiff::Timestamp;
use rusqlite::{Connection, params};
use sillok_core::{
    Error as Domain,
    action::{self, Action, Outcome},
    client::{Mutation, Occasion, Ref},
    policy::Role,
    schedule::{clock::millis, rule::Cadence, slot::Nominal},
    task::{Change, Event},
};
use uuid::Uuid;

impl Vault {
    /// Use the acting account from this session, never from a notification payload.
    pub fn act(
        &mut self,
        id: Uuid,
        occasion: Occasion,
        outcome: Outcome,
        supersedes: Option<Uuid>,
        now: Timestamp,
    ) -> Result<i64, Error> {
        let action = Box::new(Action {
            id,
            key: occasion.key,
            slot: occasion.slot,
            actor: self.account,
            at: now,
            outcome,
            supersedes,
        });
        self.commit(
            occasion.key.archive,
            vec![Mutation {
                id,
                change: Change::Act { action },
            }],
            now,
        )
    }
}

/// Reject forged responsibility, stale rules, wrong times and cross-slot corrections.
pub(crate) fn apply(
    conn: &Connection,
    event: &Event,
    entry: &Action,
    role: Role,
    session: Session,
) -> Result<(), Error> {
    let key = entry.key;
    if key.archive != event.archive || entry.id != event.id || event.author != entry.actor {
        return Err(Domain::Denied.into());
    }
    let item = Ref {
        archive: key.archive,
        item: key.series,
    };
    let mut plan = match plans::revision(conn, item, key.revision, entry.slot.when) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match super::responsibility::authorize(
        conn,
        &mut plan,
        key.archive,
        event.author,
        session.epoch,
        entry.slot.when,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    if session.local {
        let live=match conn.query_row("SELECT EXISTS(SELECT 1 FROM item WHERE item_archive_id=?1 AND item_id=?2 AND item_reason IS NULL AND item_status<>'completed')",params![item.archive,item.item],|r|r.get::<_,bool>(0)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if !live {
            return Err(Domain::Conflict.into());
        }
    }
    let series = Series::new(key.archive, key.revision, key.member);
    let anchor = match key.nominal {
        Nominal::After(Some(id)) => {
            let value = match series.anchor(conn, Some(id)) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            value
        }
        _ => None,
    };
    match plan.rule.verify(&entry.slot, anchor) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let depth = match anchor {
        Some(value) => value.closed.saturating_add(1),
        None => 1,
    };
    let slot = match evidence::encode(&key) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut entries = match evidence::actions(conn, &key, &slot) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    // A stale button must never undo a terminal result. Concurrent remote commits still converge
    // via replay, and quantity goals deliberately accept more than one contribution.
    if session.local && entry.supersedes.is_none() && !entries.is_empty() {
        let current = match action::replay(&entries, session.account) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if current.winner.is_some_and(|winner| match winner.outcome {
            Outcome::Skip => true,
            Outcome::Done { .. } => !matches!(plan.rule.cadence, Cadence::Goal { .. }),
            _ => false,
        }) {
            return Err(Domain::Conflict.into());
        }
    }
    let previous = entry
        .supersedes
        .and_then(|target| entries.iter().find(|a| a.id == target));
    match entry.authorize(role, plan.assignment, &entry.slot, previous) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    if let Outcome::Snooze { until } = entry.outcome {
        if session.local {
            let bounds =
                match super::snooze::bounds(conn, &plan.rule, item, entry.slot.when, entry.at) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
            if !bounds.accepts(until) {
                return Err(Domain::Conflict.into());
            }
        }
        if entry.at.duration_until(until) > jiff::SignedDuration::from_hours(168) {
            return Err(Domain::Invalid("snooze exceeds one week").into());
        }
    }
    entries.push(*entry);
    let result = match action::replay(&entries, session.account) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let closed = matches!(entry.outcome, Outcome::Done { .. } | Outcome::Skip);
    let until = match entry.outcome {
        Outcome::Snooze { until } => Some(millis(until)),
        _ => None,
    };
    match conn.execute("INSERT INTO outcome(outcome_archive_id,outcome_revision,outcome_id,outcome_slot,outcome_member,outcome_depth,outcome_due_ms,outcome_actual_ms,outcome_closed,outcome_snoozed_ms)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
        params![key.archive,key.revision,entry.id,&slot,series.member,depth,millis(entry.slot.when),millis(entry.at),closed,until]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute("UPDATE outcome SET outcome_winner=0,outcome_amount=0 WHERE outcome_archive_id=?1 AND outcome_revision=?2 AND outcome_slot=?3 AND outcome_winner=1",
        params![key.archive,key.revision,&slot]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    if let Some(winner) = result.winner {
        let amount = match (&plan.rule.cadence, winner.outcome) {
            (Cadence::Goal { .. }, _) => result.total as i64,
            (_, Outcome::Done { amount }) => i64::from(amount),
            _ => 0,
        };
        match conn.execute("UPDATE outcome SET outcome_winner=1,outcome_amount=?3 WHERE outcome_archive_id=?1 AND outcome_id=?2",
            params![key.archive,winner.id,amount]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    if matches!(key.nominal, Nominal::After(_)) {
        match reconcile(conn, series, depth, result.winner) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// A correction can detach a completion-relative chain. Keep old evidence for review.
fn reconcile(
    conn: &Connection,
    series: Series,
    depth: u32,
    winner: Option<Action>,
) -> Result<(), Error> {
    let parent = match winner {
        Some(action) if action.anchor(depth).is_some() => Some(action.id),
        _ => None,
    };
    let next=match conn.query_row("SELECT EXISTS(SELECT 1 FROM outcome WHERE outcome_archive_id=?1 AND outcome_revision=?2 AND outcome_member=?3 AND outcome_winner=1 AND outcome_depth>?4)",
        params![series.archive,series.revision,series.member,depth],|r|r.get::<_,bool>(0)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !next {
        return Ok(());
    }
    if let Some(id) = parent {
        let slot = match serde_json::to_vec(&(
            Nominal::After(Some(id)),
            (!series.member.is_nil()).then_some(series.member),
        )) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let intact=match conn.query_row("SELECT EXISTS(SELECT 1 FROM outcome WHERE outcome_archive_id=?1 AND outcome_revision=?2 AND outcome_slot=?3 AND outcome_winner=1)",params![series.archive,series.revision,slot],|r|r.get::<_,bool>(0)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if intact {
            return Ok(());
        }
    }
    match conn.execute("UPDATE ledger SET ledger_conflict=1 WHERE ledger_archive_id=?1 AND ledger_id IN (SELECT outcome_id FROM outcome WHERE outcome_archive_id=?1
        AND outcome_revision=?2 AND outcome_member=?3 AND outcome_depth>?4 AND outcome_winner=1)",params![series.archive,series.revision,series.member,depth]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute("UPDATE outcome SET outcome_winner=0 WHERE outcome_archive_id=?1 AND outcome_revision=?2 AND outcome_member=?3 AND outcome_depth>?4 AND outcome_winner=1",
        params![series.archive,series.revision,series.member,depth]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
