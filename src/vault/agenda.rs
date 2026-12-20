//! Compact actionable rows alongside a planned and actual timeline.

use super::{
    ledger,
    range::{Revision, selected},
    report::Span,
    samples::Visit,
};
use crate::error::SillokError as Error;
use jiff::Timestamp;
use rusqlite::{Connection, params_from_iter};
use sillok_core::{
    Error as Domain,
    client::{Card, Pane, Tick},
    schedule::{clock::millis, rule::Cadence},
    task::Change,
};
use uuid::Uuid;

/// Keep the latest missed opportunity or nearest future opportunity in the row.
pub(crate) fn build(
    cards: &mut [Card],
    revisions: Vec<Revision>,
    pane: Pane,
    span: &Span,
    now: Timestamp,
    account: Uuid,
) -> Result<(Vec<Tick>, bool), Error> {
    let mut timeline = Vec::new();
    let mut condensed = false;
    let mut visit = Visit {
        span,
        now,
        account,
        budget: 65536,
        preview: pane == Pane::Upcoming,
    };
    for version in revisions {
        let card = match cards.get_mut(version.index) {
            Some(value) => value,
            None => return Err(Domain::Reference.into()),
        };
        let mut count = 0;
        let goal = matches!(version.plan.rule.cadence, Cadence::Goal { .. });
        let amount = match &version.plan.measure {
            Some(m) => m.amount,
            None => 1,
        };
        let complete = match visit.run(card.key, &version, |sample| {
            let mut at = sample.at;
            card.summary += sample.counts;
            let actionable = at.eligible && (if goal { sample.goal_open } else { at.open() });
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
                    if sample.goal_open {
                        at.outcome = None;
                    }
                    card.next = Some(at);
                    card.amount = amount;
                }
            }
            if timeline.len() < 512 && count < 64 {
                timeline.push(Tick {
                    key: card.key,
                    when: at.slot.when,
                    planned: Some(sample.at),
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
    Ok((timeline, condensed))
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
    sql.push_str("SELECT idx,coalesce(event_occurred_at_ms,ledger_recorded_ms),ledger_body,event_kind FROM selected
        JOIN ledger ON ledger_archive_id=a AND ledger_item_id=i LEFT JOIN event ON event_id=ledger_legacy_id
        WHERE coalesce(event_occurred_at_ms,ledger_recorded_ms)>=? AND coalesce(event_occurred_at_ms,ledger_recorded_ms)<?
        ORDER BY 2,ledger_id LIMIT 257");
    args.extend([millis(span.from).into(), millis(span.until).into()]);
    let mut stmt = match conn.prepare_cached(&sql) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match stmt.query(params_from_iter(&args)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    for _ in 0..=256 {
        let next = match rows.next() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let row = match next {
            Some(row) => row,
            None => return Ok(false),
        };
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
        let mut when = match Timestamp::from_millisecond(ms) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let data: Option<Vec<u8>> = match row.get(2) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let label = match data {
            Some(data) => {
                let event = match ledger::decode(&data) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                if let Change::Act { action } = &event.change {
                    when = action.at;
                }
                ledger::label(&event.change).to_owned()
            }
            None => {
                let kind = match row.get(3) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                kind
            }
        };
        timeline.push(Tick {
            key: card.key,
            when,
            planned: None,
            label: format!(
                "{label} · {}",
                card.title.chars().take(128).collect::<String>()
            ),
        });
    }
    Ok(true)
}
