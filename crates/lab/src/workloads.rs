//! Record raw timings for the local engine only. IPC and UI are measured separately.
use crate::{
    Result,
    fixtures::{DATE, MARK, ZONE},
    metrics::Distribution,
};
use jiff::Timestamp;
use sillok::vault::profile::Vault;
use sillok_core::{
    client::{Mutation, Pane, Query},
    task::{Change, Item},
};
use std::time::Instant;
use uuid::Uuid;
/// Place rare and frequent matches in the report. Do not accept an empty page as a successful search.
pub fn views(
    v: &mut Vault,
    mut query: Query,
    samples: u16,
    turns: u16,
    now: Timestamp,
) -> Result<serde_json::Value> {
    let mut today = Vec::new();
    let mut activity = Vec::new();
    let mut text = Vec::new();
    let mut rare = Vec::new();
    let mut year = Vec::new();
    let mut meta = Vec::new();
    for _ in 0..samples {
        let start = Instant::now();
        match v.state() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        meta.push(start.elapsed().as_micros() as u64);
        let start = Instant::now();
        match v.page(&query, now) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        today.push(start.elapsed().as_micros() as u64);
        query.pane = Pane::Journal;
        let start = Instant::now();
        let page = match v.page(&query, now) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        activity.push(start.elapsed().as_micros() as u64);
        if page.timeline.is_empty() || page.timeline.iter().any(|t| t.activity.is_none()) {
            return Err(anyhow::anyhow!("missing task activity"));
        }
        drop(page);
        query.pane = Pane::Search;
        for (word, out) in [("노트", &mut text), (MARK, &mut rare)] {
            query.text = word.into();
            let start = Instant::now();
            let page = match v.page(&query, now) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            out.push(start.elapsed().as_micros() as u64);
            if page.items.is_empty() {
                return Err(anyhow::anyhow!("missing search result"));
            }
        }
        query.text.clear();
        query.pane = Pane::Insights;
        query.limit = 16;
        query.date = jiff::civil::date(2025, 12, 21);
        let start = Instant::now();
        let mut count = 0;
        for _ in 0..128 {
            let part = match v.report(&query, 365, now) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if part.incomplete {
                return Err(anyhow::anyhow!("partial report"));
            }
            count += part.days.iter().map(|d| d.counts.missed).sum::<u64>();
            query.after = part.next;
            if query.after.is_none() {
                break;
            }
        }
        year.push(start.elapsed().as_micros() as u64);
        if count < 250000 || query.after.is_some() {
            return Err(anyhow::anyhow!("incomplete year"));
        }
        query = Query::today(DATE, ZONE.into());
    }
    let mut mixed = Vec::new();
    let mut by_pane: [Vec<u64>; 4] = std::array::from_fn(|_| Vec::new());
    for i in 0..turns {
        query.pane = match i % 4 {
            0 => Pane::Today,
            1 => Pane::Upcoming,
            2 => Pane::All,
            _ => Pane::Inbox,
        };
        let date = match DATE.checked_sub(jiff::SignedDuration::from_hours(24 * i64::from(i % 91)))
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        query.date = date;
        let start = Instant::now();
        match v.page(&query, now) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let time = start.elapsed().as_micros() as u64;
        mixed.push(time);
        by_pane[usize::from(i % 4)].push(time);
    }
    let [agenda, upcoming, all, inbox] = by_pane;
    Ok(serde_json::json!({
        "mixed_today":Distribution::report(agenda), "upcoming":Distribution::report(upcoming),
        "all":Distribution::report(all), "inbox":Distribution::report(inbox),
        "activity":Distribution::report(activity),
        "metadata":Distribution::report(meta),"today":Distribution::report(today),
        "unicode_search":Distribution::report(text),"rare_search":Distribution::report(rare),
        "year":Distribution::report(year),"mixed":Distribution::report(mixed)
    }))
}

/// Each write includes validation, canonical encoding, outbox insertion and a synchronous commit.
pub fn edits(v: &mut Vault, archive: Uuid, turns: u16, now: Timestamp) -> Result<Distribution> {
    let mut times = Vec::with_capacity(usize::from(turns));
    let id = Uuid::now_v7();
    let mut base = None;
    for n in 0..turns {
        let change = Uuid::now_v7();
        let item = Box::new(Item {
            id,
            title: format!("Edit {n}"),
            ..Item::default()
        });
        let command = Mutation {
            id: change,
            change: Change::Save { base, item },
        };
        let at = match now.checked_add(jiff::SignedDuration::from_millis(i64::from(n))) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let start = Instant::now();
        match v.commit(archive, vec![command], at) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        times.push(start.elapsed().as_micros() as u64);
        base = Some(change);
    }
    Ok(Distribution::report(times))
}
