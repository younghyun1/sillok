//! Set-based loading of visible schedule revisions, goal contributions and historical evidence.

use super::{column, evidence, ledger, report::Span};
use crate::error::SillokError as Error;
use jiff::Timestamp;
use rusqlite::{Connection, params_from_iter, types::ValueRef};
use sillok_core::{
    Error as Domain,
    action::Action,
    client::Card,
    schedule::{
        clock::millis,
        slot::{Anchor, Nominal},
    },
    task::{Change, Plan},
};
use std::collections::{BTreeMap, HashMap};
use uuid::Uuid;

/// Only authorized page identities may enter the CTE. PostgreSQL never sees these values.
pub(crate) fn selected(cards: &[Card]) -> (String, Vec<ValueRef<'_>>) {
    let mut sql = String::with_capacity(768 + cards.len() * 8);
    sql.push_str("WITH selected(idx,a,i) AS (VALUES ");
    let mut args = Vec::with_capacity(3 * cards.len() + 4);
    for (n, card) in cards.iter().enumerate() {
        if n > 0 {
            sql.push(',');
        }
        sql.push_str("(?,?,?)");
        args.extend([
            ValueRef::Integer(n as i64),
            ValueRef::Blob(card.key.archive.as_bytes()),
            ValueRef::Blob(card.key.item.as_bytes()),
        ]);
    }
    sql.push_str(") ");
    (sql, args)
}

/// Projection input for a single rule version. Prior actions retain their original UTC offset.
pub(crate) struct Revision {
    pub index: usize,
    pub id: Uuid,
    pub plan: Box<Plan>,
    pub until: Timestamp,
    pub allowed: bool,
    pub winners: BTreeMap<Nominal, (Action, u64)>,
    pub anchor: Option<Anchor>,
    pub progress: Option<(Timestamp, u64)>,
}

/// The next version bounds the old one even when the next version disables scheduling.
pub(crate) fn fetch(
    conn: &Connection,
    cards: &[Card],
    span: &Span,
    account: Uuid,
) -> Result<Vec<Revision>, Error> {
    if cards.is_empty() {
        return Ok(Vec::new());
    }
    let (mut sql, mut args) = selected(cards);
    sql.push_str(", versions AS (SELECT idx,a,i,schedule_revision,schedule_enabled,schedule_boundary_ms,
        lead(schedule_boundary_ms) OVER(PARTITION BY a,i ORDER BY schedule_boundary_ms) last
        FROM selected JOIN schedule ON schedule_archive_id=a AND schedule_item_id=i WHERE schedule_active=1)
        SELECT idx,schedule_revision,ledger_body,last,member_role<>'viewer',member_eligible_ms,baseline_anchor_body,progress_start_ms,progress_amount FROM versions
        JOIN ledger ON ledger_archive_id=a AND ledger_id=schedule_revision JOIN archive ON archive_id=a
        JOIN member ON member_archive_id=a AND member_epoch=archive_epoch AND member_account_id=?
        LEFT JOIN progress ON progress_archive_id=a AND progress_revision=schedule_revision
        LEFT JOIN baseline_anchor ON baseline_anchor_archive_id=a AND baseline_anchor_revision=schedule_revision
        WHERE schedule_enabled=1 AND schedule_boundary_ms<? AND (last IS NULL OR last>?)
        ORDER BY idx,schedule_boundary_ms LIMIT 1025");
    args.extend([
        ValueRef::Blob(account.as_bytes()),
        ValueRef::Integer(millis(span.until)),
        ValueRef::Integer(millis(span.from)),
    ]);
    let mut stmt = match conn.prepare_cached(&sql) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match stmt.query(params_from_iter(args)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut revisions = Vec::new();
    let mut positions = HashMap::new();
    let mut budget = 4_194_304_usize;
    loop {
        let next = match rows.next() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let r = match next {
            Some(row) => row,
            None => break,
        };
        if revisions.len() == 1024 {
            return Err(Domain::Limit.into());
        }
        let index: u32 = match r.get(0) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let index = index as usize;
        let card = match cards.get(index) {
            Some(card) => card,
            None => return Err(Domain::Reference.into()),
        };
        let id = match r.get(1) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let bytes = match column::blob(r, 2) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        budget = match budget.checked_sub(bytes.len()) {
            Some(value) => value,
            None => return Err(Domain::Limit.into()),
        };
        let event = match ledger::decode(bytes) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut plan = match event.change {
            Change::Schedule {
                plan: Some(value), ..
            } => value,
            _ => return Err(Domain::Reference.into()),
        };
        let stop: Option<i64> = match r.get(3) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let until = match stop {
            Some(ms) => match Timestamp::from_millisecond(ms) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            },
            None => Timestamp::MAX,
        };
        let participant: bool = match r.get(4) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let eligible = match r.get(5) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let active = match super::responsibility::project(&mut plan, eligible) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if !active {
            continue;
        }
        let anchor = match column::optional(r, 6) {
            Ok(Some(bytes)) => match serde_json::from_slice(bytes) {
                Ok(value) => Some(value),
                Err(error) => return Err(error.into()),
            },
            Ok(None) => None,
            Err(error) => return Err(error),
        };
        let start = match r.get::<_, Option<i64>>(7) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let progress = if let Some(ms) = start {
            let at = match Timestamp::from_millisecond(ms) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let value = match r.get::<_, i64>(8) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            Some((at, value as u64))
        } else {
            None
        };
        let allowed = participant
            && plan.assignment.member(account).is_ok()
            && !card.trashed
            && !card.completed;
        positions.insert((card.key.archive, id), revisions.len());
        revisions.push(Revision {
            index,
            id,
            plan,
            until,
            allowed,
            winners: BTreeMap::new(),
            anchor,
            progress,
        });
    }
    drop(rows);
    drop(stmt);
    if !revisions.is_empty() {
        match winners(conn, cards, span, account, &positions, &mut revisions) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(revisions)
}

/// Include the edges of partial goal weeks. Seek directly to the last completion-relative anchor for the series.
fn winners(
    conn: &Connection,
    cards: &[Card],
    span: &Span,
    account: Uuid,
    positions: &HashMap<(Uuid, Uuid), usize>,
    revisions: &mut [Revision],
) -> Result<(), Error> {
    let (mut sql, mut args) = selected(cards);
    sql.push_str("SELECT a,schedule_revision,ledger_body,outcome_amount,outcome_depth FROM selected
        JOIN schedule ON schedule_archive_id=a AND schedule_item_id=i AND schedule_active=1
        JOIN outcome ON outcome_archive_id=a AND outcome_revision=schedule_revision AND outcome_winner=1
        JOIN ledger ON ledger_archive_id=a AND ledger_id=outcome_id
        WHERE outcome_member IN (?,?) AND ((outcome_due_ms>=? AND outcome_due_ms<?)
         OR (schedule_frequency='after' AND outcome_id=(SELECT o.outcome_id FROM outcome o
          WHERE o.outcome_archive_id=a AND o.outcome_revision=schedule_revision AND o.outcome_member=outcome.outcome_member
            AND o.outcome_winner=1 AND o.outcome_closed=1 ORDER BY o.outcome_depth DESC LIMIT 1))) LIMIT 16385");
    args.extend([
        ValueRef::Blob(account.as_bytes()),
        ValueRef::Blob(&[0; 16]),
        ValueRef::Integer(millis(span.from) - 691200000),
        ValueRef::Integer(millis(span.until) + 691200000),
    ]);
    let mut stmt = match conn.prepare_cached(&sql) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match stmt.query(params_from_iter(args)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    for _ in 0..=16384 {
        let next = match rows.next() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let row = match next {
            Some(r) => r,
            None => return Ok(()),
        };
        let archive = match row.get(0) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let id = match row.get(1) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let entry = match positions
            .get(&(archive, id))
            .and_then(|index| revisions.get_mut(*index))
        {
            Some(value) => value,
            None => continue,
        };
        let bytes = match column::blob(row, 2) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let op = match evidence::action(bytes) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let amount: i64 = match row.get(3) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let depth: u32 = match row.get(4) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if matches!(op.key.nominal, Nominal::After(_))
            && entry.anchor.is_none_or(|a| a.closed < depth)
            && let Some(anchor) = op.anchor(depth)
        {
            entry.anchor = Some(anchor);
        }
        entry.winners.insert(op.key.nominal, (op, amount as u64));
    }
    Err(Domain::Limit.into())
}
