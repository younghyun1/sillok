//! Additive report paging. No mixing snapshots or averaging precomputed percentages.

use super::{
    cache,
    events::{Message, Panel},
    jobs::Job,
    model::App,
};
use iced::Task;
use jiff::SignedDuration;
use sillok::local::api::Request;
use sillok_core::client::{Cursor, Report};
use std::fmt::Write;

impl App {
    /// Align a report to the inclusive end date selected in the view.
    pub fn report_page(&mut self, after: Option<Cursor>) -> Task<Message> {
        let mut query = self.query.clone();
        query.date = match query
            .date
            .checked_sub(SignedDuration::from_hours(i64::from(self.days - 1) * 24))
        {
            Ok(date) => date,
            Err(_) => return self.fail("Choose a later date."),
        };
        query.limit = 16;
        query.after = after;
        self.call(
            Job::Report(self.revision),
            Request::Report {
                query,
                days: self.days,
            },
        )
    }

    /// Cap distinct measures while still rendering aggregate opportunity counts for all items.
    pub fn combine(&mut self, part: Report) -> Task<Message> {
        let next = part.next;
        match &mut self.report {
            Some(report) => {
                if report.generation != part.generation {
                    return self.fetch();
                }
                report.next = next;
                if let Some(ms) = part.refresh_ms
                    && report.refresh_ms.is_none_or(|v| ms < v)
                {
                    report.refresh_ms = Some(ms);
                }
                report.incomplete |= part.incomplete;
                report.chores.append(part.chores);
                for (day, value) in report.days.iter_mut().zip(part.days) {
                    day.counts += value.counts;
                    day.work = day.work.saturating_add(value.work);
                }
                for (hour, value) in report.hours.iter_mut().zip(part.hours) {
                    *hour += value;
                }
                for quantity in part.amounts {
                    let room = report.amounts.len() < 128;
                    match report
                        .amounts
                        .iter_mut()
                        .find(|v| v.unit == quantity.unit && v.scale == quantity.scale)
                    {
                        Some(v) => v.amount = v.amount.saturating_add(quantity.amount),
                        None if room => report.amounts.push(quantity),
                        None => report.incomplete = true,
                    }
                }
            }
            None => self.report = Some(part),
        }
        if next.is_some() {
            return self.report_page(next);
        }
        if self
            .report
            .as_ref()
            .and_then(|r| r.refresh_ms)
            .is_some_and(|ms| ms <= jiff::Timestamp::now().as_millisecond())
        {
            return self.fetch();
        }
        self.cache
            .loaded(&self.query, cache::span(&self.query, self.days), self.now);
        self.loading = false;
        Task::none()
    }

    /// The explicit clipboard export contains only dates and numeric daily totals.
    pub fn export(&mut self) -> Task<Message> {
        let report = match &self.report {
            Some(value)
                if self.panel == Panel::Export && !value.incomplete && value.next.is_none() =>
            {
                value
            }
            _ => return self.fail("Wait for a complete report before exporting."),
        };
        let mut csv = String::from(
            "date,done,missed,skipped,paused,upcoming,late,latency_ms,work_events\r\n",
        );
        for day in &report.days {
            let s = day.counts;
            if write!(
                csv,
                "{},{},{},{},{},{},{},{},{}\r\n",
                day.date,
                s.done,
                s.missed,
                s.skipped,
                s.paused,
                s.upcoming,
                s.late,
                s.latency_ms,
                day.work
            )
            .is_err()
            {
                return self.fail("Could not prepare the export.");
            }
        }
        self.panel = Panel::Main;
        Task::batch([
            iced::clipboard::write(csv),
            self.toast("CSV sent to clipboard", None),
        ])
    }
}
