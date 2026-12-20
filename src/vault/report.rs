//! Bounded, timezone-aware planned-day reporting with separate Work activity counts.

use super::{profile::Vault, range, samples::Visit};
use crate::error::SillokError as Error;
use jiff::{SignedDuration, Timestamp, civil::Date, tz::TimeZone};
use sillok_core::{
    Error as Domain,
    analytics::Summary,
    client::{Day, Pane, Quantity, Query, Report},
    schedule::{calendar, clock::resolve},
};

/// Local midnights, including days that are shorter than 24 hours.
pub(crate) struct Span {
    pub zone: TimeZone,
    pub from: Timestamp,
    pub until: Timestamp,
    pub first: Date,
}

impl Span {
    /// Explicit calendar arithmetic, never machine timezone or a fixed UTC offset.
    pub fn new(query: &Query, days: u16) -> Result<Self, Error> {
        if !(1..=366).contains(&days) || query.zone.len() > 128 {
            return Err(Domain::Limit.into());
        }
        let zone = match TimeZone::get(&query.zone) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let first = if query.pane == Pane::Upcoming {
            match query.date.tomorrow() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            }
        } else {
            query.date
        };
        let end = match first.checked_add(SignedDuration::from_hours(24 * i64::from(days))) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let (from, _) = match resolve(&zone, first.at(0, 0, 0, 0)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let (until, _) = match resolve(&zone, end.at(0, 0, 0, 0)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
            zone,
            from,
            until,
            first,
        })
    }
}

impl Vault {
    /// A partial result is explicitly marked. A different generation invalidates accumulated pages.
    pub fn report(&mut self, query: &Query, length: u16, now: Timestamp) -> Result<Report, Error> {
        if query.pane != Pane::Insights {
            return Err(Domain::Invalid("insights filter").into());
        }
        let generation = match self.generation() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let span = match Span::new(query, length) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let (cards, next) = match self.report_candidates(query) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let revisions = match range::fetch(&self.conn, &cards, &span, self.account) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut days = Vec::with_capacity(usize::from(length));
        for day in 0..length {
            let date = match span
                .first
                .checked_add(SignedDuration::from_hours(i64::from(day) * 24))
            {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            days.push(Day {
                date,
                work: 0,
                counts: Summary::default(),
            });
        }
        let mut hours = vec![Summary::default(); 7 * 24];
        let mut amounts: Vec<Quantity> = Vec::new();
        let mut incomplete = false;
        let mut visit = Visit {
            span: &span,
            account: self.account,
            now,
            budget: 131072,
            preview: false,
            refresh_ms: None,
        };
        for revision in revisions {
            let card = match cards.get(revision.index) {
                Some(card) => card,
                None => return Err(Domain::Reference.into()),
            };
            let mut total = 0_u64;
            let same_zone = query.zone == revision.plan.rule.zone;
            let complete = match visit.run(card.key, &revision, |sample| {
                let slot = sample.at.slot;
                // Fresh slots already have their wall time. Moves, DST gaps and
                // historical actions must use the current reporting zone.
                let local =
                    if same_zone && !slot.moved && !slot.adjusted && sample.at.action.is_none() {
                        slot.wall
                    } else {
                        span.zone.to_datetime(slot.when)
                    };
                let index = calendar::days(span.first, local.date()) as usize;
                if let Some(day) = days.get_mut(index) {
                    day.counts += sample.counts;
                }
                let hour =
                    local.weekday().to_monday_zero_offset() as usize * 24 + local.hour() as usize;
                if let Some(cell) = hours.get_mut(hour) {
                    *cell += sample.counts;
                }
                total = total.saturating_add(sample.amount);
            }) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            incomplete |= !complete;
            if let Some(measure) = revision.plan.measure
                && total > 0
            {
                match amounts
                    .iter_mut()
                    .find(|q| q.scale == measure.scale && q.unit == *measure.unit.as_ref())
                {
                    Some(q) => q.amount = q.amount.saturating_add(total),
                    None => amounts.push(Quantity {
                        unit: measure.unit.into_inner(),
                        scale: measure.scale,
                        amount: total,
                    }),
                }
            }
        }
        match self.activity_counts(query, &span, &mut days) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(Report {
            refresh_ms: visit.refresh_ms,
            generation,
            next,
            days,
            hours,
            amounts,
            incomplete,
        })
    }
}
