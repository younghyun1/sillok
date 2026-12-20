//! Bounded, timezone-aware planned-day reporting with separate Work activity counts.

use super::{profile::Vault, range, samples::Visit};
use crate::error::SillokError as Error;
use jiff::{SignedDuration, Timestamp, civil::Date, tz::TimeZone};
use rusqlite::{Connection, params_from_iter};
use sillok_core::{
    Error as Domain,
    analytics::Summary,
    client::{Card, Day, Pane, Quantity, Query, Report},
    schedule::{
        calendar,
        clock::{millis, resolve},
    },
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
            let value = match query.date.tomorrow() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            value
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

    /// Calendar label lookup is independent of the UTC duration of the day.
    fn index(&self, when: Timestamp) -> usize {
        calendar::days(self.first, self.zone.to_datetime(when).date()) as usize
    }
}

impl Vault {
    /// A partial result is explicitly marked. A different generation invalidates accumulated pages.
    pub fn report(&self, query: &Query, length: u16, now: Timestamp) -> Result<Report, Error> {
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
        let (cards, next) = match self.cards(query, query.after, query.limit) {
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
            let complete = match visit.run(card.key, &revision, |sample| {
                let at = sample.at.slot.when;
                let local = span.zone.to_datetime(at);
                if let Some(day) = days.get_mut(span.index(at)) {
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
        incomplete |= match work(&self.conn, &cards, self.work, &span, &mut days) {
            Ok(v) => v,
            Err(error) => return Err(error),
        };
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

/// Activity is an event count. It never contributes to the adherence denominator or hours worked.
fn work(
    conn: &Connection,
    cards: &[Card],
    archive: uuid::Uuid,
    span: &Span,
    days: &mut [Day],
) -> Result<bool, Error> {
    if !cards.iter().any(|card| card.key.archive == archive) {
        return Ok(false);
    }
    let (mut sql, mut args) = range::selected(cards);
    sql.push_str(
        "SELECT event_occurred_at_ms FROM selected JOIN event ON event_record_id=i WHERE a=?
        AND event_occurred_at_ms>=? AND event_occurred_at_ms<? LIMIT 65537",
    );
    args.extend([
        super::selection::id(archive),
        millis(span.from).into(),
        millis(span.until).into(),
    ]);
    let mut stmt = match conn.prepare_cached(&sql) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match stmt.query(params_from_iter(&args)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    for _ in 0..=65536 {
        let next = match rows.next() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let row = match next {
            Some(row) => row,
            None => return Ok(false),
        };
        let ms = match row.get(0) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let time = match Timestamp::from_millisecond(ms) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if let Some(day) = days.get_mut(span.index(time)) {
            day.work += 1;
        }
    }
    Ok(true)
}
