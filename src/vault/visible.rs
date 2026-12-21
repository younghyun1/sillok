//! Page by source order, then sort the visible slice by the next actionable occurrence.
use super::{agenda, profile::Vault, range, report::Span};
use crate::error::SillokError as Error;
use jiff::{Timestamp, civil::Date};
use sillok_core::client::{Card, Cursor, Pane, Query, Tick};

#[derive(Default)]
pub(super) struct Slice {
    pub refresh_ms: Option<i64>,
    pub items: Vec<Card>,
    pub next: Option<Cursor>,
    pub timeline: Vec<Tick>,
    pub condensed: bool,
}

/// Keep in sync with the virtual SQLite sort column. This is independent of display order.
pub(super) fn cursor(card: &Card) -> Cursor {
    Cursor::Item {
        lane: match card.agenda_rank {
            Some(value) => value,
            None if card.scheduled => 0,
            None if card.due.is_some() => 1,
            None => 2,
        },
        updated: card.updated,
        key: card.key,
    }
}

/// Inactive seasons, closed slots or a quiet day can hide an entire page of calendar candidates.
/// A cursor read examines up to eight batches. A numbered page continues until full or exhausted.
pub(super) fn collect(
    vault: &Vault,
    query: &Query,
    span: &Span,
    now: Timestamp,
    start: Option<Cursor>,
) -> Result<Slice, Error> {
    if !(1..=128).contains(&query.limit) || query.text.len() > 512 {
        return Err(sillok_core::Error::Limit.into());
    }
    if query.pane == Pane::Journal {
        return super::journal::read(vault, query, span, start);
    }
    let calendar = matches!(query.pane, Pane::Today | Pane::Upcoming);
    let mut result = Slice {
        next: start,
        ..Slice::default()
    };
    let target = usize::from(query.limit);
    // Cursor readers may return a continuation after eight sparse batches. Numbered readers
    // count only visible items, so must fill the requested page across any inactive schedules.
    let mut attempts = 0;
    loop {
        attempts += 1;
        let size = if calendar {
            query.limit.max(16)
        } else {
            query.limit
        };
        let (mut batch, after) = match vault.cards(query, result.next, size) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        // The continuation belongs to the last root. Expanded rows share the same schedule read.
        if query.pane != Pane::Today
            && let Some(outline) = &query.outline
        {
            batch = match super::outline::attach(vault, query, outline, batch) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
        }
        let schedules = match range::fetch(&vault.conn, &batch, span, vault.account) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let agenda::Planned {
            mut ticks,
            overflow,
            refresh_ms,
        } = match agenda::build(&mut batch, schedules, query.pane, span, now, vault.account) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if let Some(ms) = refresh_ms
            && result.refresh_ms.is_none_or(|v| ms < v)
        {
            result.refresh_ms = Some(ms);
        }
        result.condensed |= overflow;
        let remaining = target - result.items.len();
        let mut count = 0;
        let mut consumed = batch.len();
        if calendar {
            for (index, row) in batch.iter().enumerate() {
                if visible(row, query) {
                    count += 1;
                }
                if count == remaining {
                    consumed = index + 1;
                    break;
                }
            }
        }
        result.next = after;
        if consumed < batch.len() {
            batch.truncate(consumed);
            result.next = batch.last().map(cursor);
            let used = batch
                .iter()
                .map(|c| c.key)
                .collect::<std::collections::BTreeSet<_>>();
            ticks.retain(|t| used.contains(&t.key));
        }
        if !calendar && result.timeline.len() < 512 {
            let extra = match agenda::activity(&vault.conn, &batch, span, &mut ticks) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            result.condensed |= extra;
        }
        if result.timeline.len() + ticks.len() > 512 {
            result.condensed = true;
        }
        result
            .timeline
            .extend(ticks.into_iter().take(512 - result.timeline.len()));
        result
            .items
            .extend(batch.into_iter().filter(|c| visible(c, query)));
        if result.next.is_none()
            || result.items.len() >= target
            || (attempts == 8 && query.number.is_none())
        {
            break;
        }
    }
    if query.pane == Pane::Today {
        let recent = match super::journal::read(vault, query, span, None) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        result.condensed |= recent.condensed;
        result.condensed |= super::journal::merge(&mut result.timeline, recent.timeline);
    }
    result
        .timeline
        .sort_unstable_by_key(|t| (t.when, t.key, t.planned.is_none()));
    if query.pane == Pane::Today && query.view.is_none() && now >= span.from && now < span.until {
        arrange_today(&mut result.items, now, query.date);
    } else if calendar {
        result.items.sort_by_key(|c| {
            (
                c.next.is_none(),
                c.next.as_ref().map(|o| o.list_time()),
                c.due.is_none(),
                c.due,
            )
        });
    }
    if query.pane == Pane::Today && query.view.is_none() {
        // Parked pages can be re-opened after a day boundary without any committed writes.
        let boundary = if now < span.from {
            span.from
        } else {
            span.until
        };
        let ms = boundary.as_millisecond();
        if boundary > now && result.refresh_ms.is_none_or(|next| ms < next) {
            result.refresh_ms = Some(ms);
        }
    }
    // Page and sort only roots. Today's children have no occurrences of their own, so the
    // timeline and the keyset boundary remain identical through expansion and collapse.
    if query.pane == Pane::Today
        && let Some(outline) = &query.outline
    {
        result.items = match super::outline::attach(vault, query, outline, result.items) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
    }
    Ok(result)
}

#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
enum Section {
    Overdue,
    Now,
    Later,
    Flexible,
    Inactive,
}

/// Classify only the bounded result. The continuation always refers to the original database order.
fn arrange_today(items: &mut [Card], now: Timestamp, date: Date) {
    let section = |card: &Card| match &card.next {
        Some(at) if at.list_time() > now => Section::Later,
        Some(_) => Section::Now,
        None if card.scheduled => Section::Inactive,
        None if card.agenda_rank == Some(1) => Section::Overdue,
        None if card.agenda_rank == Some(2) => Section::Now,
        None if card.agenda_rank == Some(3) => Section::Flexible,
        None if card.due.is_some_and(|due| due < date) => Section::Overdue,
        None if card.due.is_some() => Section::Now,
        None => Section::Flexible,
    };
    items.sort_by_key(|card| {
        (
            section(card),
            card.next.is_none(),
            card.next.as_ref().map(|at| at.list_time()),
            card.due,
        )
    });
    let mut previous = None;
    for card in items {
        let current = section(card);
        if previous != Some(current) {
            card.section = Some(
                match current {
                    Section::Overdue => "Overdue",
                    Section::Now => "Now",
                    Section::Later => "Later",
                    Section::Flexible => "Any time",
                    Section::Inactive => "No open check-in",
                }
                .into(),
            );
            previous = Some(current);
        }
    }
}

/// The list displays only actionable slots. The timeline retains executed and skipped ones.
pub(super) fn visible(card: &Card, query: &Query) -> bool {
    match query.pane {
        Pane::Today => {
            !card.scheduled
                || card.next.is_some()
                || card.due.is_some_and(|date| date <= query.date)
        }
        Pane::Upcoming => card.next.is_some() || card.due.is_some_and(|date| date > query.date),
        _ => true,
    }
}
