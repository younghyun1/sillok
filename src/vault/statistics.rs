//! Aggregate Work with a covering time index. Calendar expansion only visits items with rule history.

use super::{
    archive,
    profile::Vault,
    report::Span,
    selection::{Selection, id},
};
use crate::error::SillokError as Error;
use rusqlite::{params_from_iter, types::Value};
use sillok_core::{
    Error as Domain,
    client::{Card, Cursor, Day, Query},
    schedule::clock::{millis, resolve},
};

/// Disabled schedules retain their historical contributions. Every chain has a single head.
const HEADS: &str = " FROM (SELECT schedule_archive_id AS a,schedule_item_id AS i
    FROM schedule INDEXED BY schedule_one_idx WHERE schedule_current=1)
    CROSS JOIN item ON item_archive_id=a AND item_id=i";

/// Only filtered views need record metadata. The index lookup by record also handles an individual drill-down.
const FILTERED: &str = " FROM event INDEXED BY event_occurred_idx
    CROSS JOIN item ON item_id=event_record_id";

/// One authorized, unfiltered Work window. The event log is append-only.
/// A backfill advances its sequence even when the event belongs to an older day.
pub(super) struct WorkDays {
    scope: sillok_core::policy::Scope,
    account: uuid::Uuid,
    sequence: i64,
    zone: String,
    first: jiff::civil::Date,
    counts: Box<[u64]>,
}

impl WorkDays {
    /// Reuse overlapping days as the user moves through the calendar.
    fn at(&self, date: jiff::civil::Date) -> Option<u64> {
        let diff = sillok_core::schedule::calendar::days(self.first, date);
        match usize::try_from(diff) {
            Ok(n) => self.counts.get(n).copied(),
            Err(_) => None,
        }
    }
}

impl Vault {
    /// Page directly in schedule primary order, independent of how many unrelated tasks were imported.
    pub(super) fn report_candidates(
        &self,
        query: &Query,
    ) -> Result<(Vec<Card>, Option<Cursor>), Error> {
        if !(1..=128).contains(&query.limit) || query.text.len() > 512 {
            return Err(Domain::Limit.into());
        }
        let mut select = match Selection::filters(
            &self.conn,
            query,
            self.account,
            self.personal,
            HEADS,
            super::selection::Projection::Cards,
        ) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if let Some(cursor) = query.after {
            let Cursor::Item { key, .. } = cursor else {
                return Err(Domain::Invalid("report cursor").into());
            };
            select.sql.push_str(" AND (a,i)>(?,?)");
            select.args.extend([id(key.archive), id(key.item)]);
        }
        select.sql.push_str(" ORDER BY a,i LIMIT ?");
        select.args.push((i64::from(query.limit) + 1).into());
        self.load_cards(select, query.limit)
    }

    /// Count activity once, at the start of a report. Civil boundaries preserve DST transitions.
    /// The result size is bounded by days even when millions of events fall in the selected year.
    pub(super) fn activity_counts(
        &mut self,
        query: &Query,
        span: &Span,
        days: &mut [Day],
    ) -> Result<(), Error> {
        if query.after.is_some()
            || query.archive.is_some_and(|a| a != self.work)
            || query.only.is_some_and(|k| k.archive != self.work)
            || query.parent.is_some_and(|k| k.archive != self.work)
        {
            return Ok(());
        }
        let (scope, _) = match archive::access(&self.conn, self.work, self.account) {
            Ok(value) => value,
            Err(Error::Domain(Domain::Denied)) if query.archive.is_none() => return Ok(()),
            Err(error) => return Err(error),
        };
        let filtered = query.category.is_some()
            || query.parent.is_some()
            || query.view.is_some()
            || !query.text.trim().is_empty();
        let sequence = if filtered || query.only.is_some() {
            None
        } else {
            let seq =
                match self
                    .conn
                    .query_row("SELECT coalesce(max(event_seq),0) FROM event", [], |r| {
                        r.get::<_, i64>(0)
                    }) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
            Some(seq)
        };
        let saved = self.daily_work.as_ref().filter(|entry| {
            Some(entry.sequence) == sequence
                && entry.scope == scope
                && entry.account == self.account
                && entry.zone == query.zone
        });
        if let Some(entry) = saved
            && entry.first == span.first
            && entry.counts.len() == days.len()
        {
            for (day, value) in days.iter_mut().zip(&entry.counts) {
                day.work = *value;
            }
            return Ok(());
        }
        let mut sql = String::from("WITH bounds(n,lo,hi) AS (VALUES ");
        let mut args = Vec::<Value>::with_capacity(days.len() * 3 + 4);
        let mut start = span.from;
        for (n, day) in days.iter_mut().enumerate() {
            let next = match day.date.tomorrow() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let end = match resolve(&span.zone, next.at(0, 0, 0, 0)) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if let Some(value) = saved.and_then(|entry| entry.at(day.date)) {
                day.work = value;
                start = end.0;
                continue;
            }
            if !args.is_empty() {
                sql.push(',');
            }
            sql.push_str("(?,?,?)");
            args.extend([
                (n as i64).into(),
                millis(start).into(),
                millis(end.0).into(),
            ]);
            start = end.0;
        }
        if args.is_empty() {
            return Ok(());
        }
        sql.push_str(") SELECT n,(SELECT count(*)");
        if filtered {
            let select = match Selection::filters(
                &self.conn,
                query,
                self.account,
                self.personal,
                FILTERED,
                super::selection::Projection::Keys,
            ) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            sql.push_str(&select.sql);
            args.extend(select.args);
            sql.push_str(" AND item_archive_id=?");
            args.push(id(self.work));
        } else if let Some(key) = query.only {
            sql.push_str(" FROM event INDEXED BY event_record_idx WHERE event_record_id=?");
            args.push(id(key.item));
        } else {
            sql.push_str(
                " FROM event INDEXED BY event_occurred_idx WHERE event_record_id IS NOT NULL",
            );
        }
        sql.push_str(" AND event_occurred_at_ms>=lo AND event_occurred_at_ms<hi) FROM bounds");
        let mut stmt = match self.conn.prepare_cached(&sql) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let values = match stmt.query_map(params_from_iter(&args), |r| <(u16, i64)>::try_from(r)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        for row in values {
            let result = match row {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            match days.get_mut(usize::from(result.0)) {
                Some(day) if result.1 >= 0 => day.work = result.1 as u64,
                _ => return Err(Domain::Reference.into()),
            }
        }
        if let Some(sequence) = sequence {
            self.daily_work = Some(WorkDays {
                scope,
                account: self.account,
                sequence,
                zone: query.zone.to_owned(),
                first: span.first,
                counts: days.iter().map(|d| d.work).collect(),
            });
        }
        Ok(())
    }
}
