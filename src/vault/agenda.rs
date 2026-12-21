//! Compact actionable rows alongside a planned and actual timeline.

use super::{
    range::{Revision, selected},
    report::Span,
    samples::Visit,
};
use crate::error::SillokError as Error;
use jiff::Timestamp;
use rusqlite::{Connection, params_from_iter, types::ValueRef};
use sillok_core::{
    Error as Domain,
    action::Outcome,
    client::{Card, Pane, Tick},
    schedule::{clock::millis, rule::Cadence},
};
use uuid::Uuid;

/// Pending clock changes include opportunities beyond a condensed timeline.
pub(super) struct Planned {
    pub ticks: Vec<Tick>,
    pub overflow: bool,
    pub refresh_ms: Option<i64>,
}

/// Keep the latest missed opportunity or nearest future opportunity in the row.
pub(super) fn build(
    cards: &mut [Card],
    revisions: Vec<Revision>,
    pane: Pane,
    span: &Span,
    now: Timestamp,
    account: Uuid,
) -> Result<Planned, Error> {
    let mut timeline = Vec::new();
    let mut condensed = false;
    let mut visit = Visit {
        span,
        now,
        account,
        budget: 65536,
        refresh_ms: None,
        preview: pane == Pane::Upcoming,
    };
    for version in revisions {
        let card = match cards.get_mut(version.index) {
            Some(value) => value,
            None => return Err(Domain::Reference.into()),
        };
        let mut count = 0;
        let goal = matches!(version.plan.rule.cadence, Cadence::Goal { .. });
        let complete = match visit.run(card.key, &version, |sample| {
            let planned = sample.occasion();
            let mut at = planned;
            card.summary += sample.counts;
            if !goal
                && sample.counts.upcoming > 0
                && matches!(at.outcome, Some(Outcome::Done { .. }))
            {
                card.early += 1;
            }
            let actionable = at.eligible && (if goal { sample.goal_open() } else { at.open() });
            if actionable {
                let when = at.slot.when;
                let take = card.next.is_none_or(|old| {
                    let prior = old.slot.when;
                    if prior > now {
                        when < prior
                    } else {
                        when <= now && when > prior
                    }
                });
                if take {
                    if sample.goal_open() {
                        at.outcome = None;
                    }
                    card.next = Some(at);
                    card.amount = at.amount;
                }
            }
            if timeline.len() < 512 && count < 64 {
                timeline.push(Tick {
                    activity: None,
                    can_undo: planned.can_undo(account, card.editable),
                    finished: None,
                    key: card.key,
                    when: at.slot.when,
                    planned: Some(planned),
                    label: card.title.chars().take(128).collect(),
                });
                count += 1;
            } else {
                condensed = true;
            }
        }) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        condensed |= !complete;
    }
    // A delayed alert becomes actionable without a new helper write, even if its original time passed.
    for at in cards.iter().filter_map(|card| card.next.as_ref()) {
        visit.boundary(at.list_time());
    }
    Ok(Planned {
        ticks: timeline,
        overflow: condensed,
        refresh_ms: visit.refresh_ms,
    })
}

/// Project legacy Work and new activity from the same day. Suppress the separate raw input for equal retries.
pub(crate) fn activity(
    conn: &Connection,
    cards: &[Card],
    span: &Span,
    timeline: &mut Vec<Tick>,
) -> Result<bool, Error> {
    if cards.is_empty() {
        return Ok(false);
    }
    let (mut sql, mut args) = selected(cards);
    sql.push_str(
        "SELECT idx,ledger_activity_ms,ledger_label FROM selected
        JOIN ledger ON ledger_archive_id=a AND ledger_item_id=i
        WHERE ledger_activity_ms>=? AND ledger_activity_ms<? AND NOT EXISTS(SELECT 1 FROM isolated JOIN archive a ON a.archive_id=isolated_archive_id
            WHERE isolated_archive_id=ledger_archive_id AND isolated_operation_id=ledger_id AND a.archive_kind='shared')
        ORDER BY 2 DESC,ledger_id DESC,ledger_archive_id DESC LIMIT 257",
    );
    args.extend([
        ValueRef::Integer(millis(span.from)),
        ValueRef::Integer(millis(span.until)),
    ]);
    let mut stmt = match conn.prepare_cached(&sql) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match stmt.query(params_from_iter(args)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut recent = Vec::new();
    let mut overflow = false;
    for index in 0..=256 {
        let next = match rows.next() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let row = match next {
            Some(row) => row,
            None => break,
        };
        if index == 256 {
            overflow = true;
            break;
        }
        let index: u32 = match row.get(0) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let card = match cards.get(index as usize) {
            Some(card) => card,
            None => return Err(Domain::Reference.into()),
        };
        let ms = match row.get(1) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let when = match Timestamp::from_millisecond(ms) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let label = match row.get_ref(2) {
            Ok(ValueRef::Text(bytes)) => match std::str::from_utf8(bytes) {
                Ok(value) => value,
                Err(_) => return Err(Domain::Reference.into()),
            },
            Ok(_) => return Err(Domain::Reference.into()),
            Err(error) => return Err(error.into()),
        };
        let caption = match super::completed::work_label(label) {
            Some(display) => display,
            None => label,
        };
        recent.push(Tick {
            activity: None,
            finished: None,
            key: card.key,
            when,
            can_undo: false,
            planned: None,
            label: format!("{caption} · {:.128}", card.title),
        });
    }
    let condensed = super::journal::merge(timeline, recent);
    Ok(overflow || condensed)
}
