//! Fold report pages on the Rust side. A concurrent edit invalidates the whole result.
use crate::{
    browse::Browse,
    error::{Fault, Result},
    gate::Mobile,
    library::ItemRef,
};
use sillok::local::api::{Reply, Request};
use sillok_core::{
    chores::{Chore, Chores},
    client::{Day, Pane},
    schedule::clock::millis,
};

#[derive(uniffi::Record)]
pub struct Stats {
    pub refresh_ms: Option<i64>,
    pub days: Vec<Daily>,
    pub chores: Vec<ChoreRow>,
    pub more_chores: bool,
    pub incomplete: bool,
    pub generation: i64,
}

/// Share the core enum directly so mobile clients cannot drift from desktop day semantics.
pub type ChoreMark = sillok_core::chores::Mark;

#[uniffi::remote(Enum)]
pub enum ChoreMark {
    Rest,
    Paused,
    Skipped,
    Planned,
    Open,
    Gap,
    Partial,
    Done,
}

#[derive(uniffi::Record)]
pub struct ChoreRow {
    pub archive: String,
    pub item: String,
    pub title: String,
    pub marks: Vec<ChoreMark>,
    pub checked: u16,
    pub gaps: u16,
    pub returns: u16,
    pub last_gap: Option<String>,
}

impl From<Chore> for ChoreRow {
    fn from(row: Chore) -> Self {
        Self {
            archive: row.key.archive.to_string(),
            item: row.key.item.to_string(),
            title: row.title,
            marks: row.marks,
            checked: row.checked,
            gaps: row.gaps,
            returns: row.returns,
            last_gap: row.last_gap.map(|date| date.to_string()),
        }
    }
}

#[derive(uniffi::Record)]
pub struct Daily {
    pub date: String,
    pub done: u64,
    pub missed: u64,
    pub skipped: u64,
    pub planned: u64,
    pub paused: u64,
    pub work: u64,
    pub late: u64,
    pub percent: Option<u64>,
}

#[derive(uniffi::Record)]
pub struct Revision {
    pub cursor: i64,
    pub when_ms: i64,
    pub label: String,
    pub author: String,
    pub conflict: bool,
}

/// The first excluded revision proves another page exists. Only visible labels cross the bridge.
#[derive(uniffi::Record)]
pub struct RevisionPage {
    pub rows: Vec<Revision>,
    pub next: Option<i64>,
}

#[uniffi::export(async_runtime = "tokio")]
impl Mobile {
    /// Yield between bounded SQL queries, so an alert action cannot queue behind an entire year.
    pub async fn insights(&self, browse: Browse, days: u16) -> Result<Stats> {
        let mut query = match browse.query() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        query.after = None;
        query.pane = Pane::Insights;
        let mut totals: Vec<Day> = Vec::new();
        let mut chores = Chores::default();
        let mut incomplete = false;
        let mut generation = -1;
        let mut refresh_ms = None;
        for _ in 0..128 {
            let reply = match self
                .request(Request::Report {
                    query: query.clone(),
                    days,
                })
                .await
            {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let Reply::Report(page) = reply else {
                return Err(Fault::Failed);
            };
            if generation == -1 {
                generation = page.generation;
                totals = page.days;
            } else if generation != page.generation || totals.len() != page.days.len() {
                return Err(Fault::Conflict);
            } else {
                for (target, entry) in totals.iter_mut().zip(page.days) {
                    target.counts += entry.counts;
                    target.work = target.work.saturating_add(entry.work);
                }
            }
            if let Some(ms) = page.refresh_ms
                && refresh_ms.is_none_or(|v| ms < v)
            {
                refresh_ms = Some(ms);
            }
            incomplete |= page.incomplete;
            chores.append(page.chores);
            query.after = page.next;
            if query.after.is_none() {
                break;
            }
        }
        let days = totals
            .into_iter()
            .map(|d| Daily {
                date: d.date.to_string(),
                done: d.counts.done,
                missed: d.counts.missed,
                skipped: d.counts.skipped,
                planned: d.counts.upcoming,
                paused: d.counts.paused,
                late: d.counts.late,
                percent: d.counts.percent(),
                work: d.work,
            })
            .collect();
        Ok(Stats {
            refresh_ms,
            days,
            chores: chores.rows.into_iter().map(ChoreRow::from).collect(),
            more_chores: chores.more,
            incomplete: incomplete || query.after.is_some(),
            generation,
        })
    }

    /// Activity positions are opaque to the native client.
    pub async fn history(&self, target: ItemRef, before: Option<i64>) -> Result<Vec<Revision>> {
        match self.history_page(target, before, 128).await {
            Ok(page) => Ok(page.rows),
            Err(error) => Err(error),
        }
    }

    /// Page independently of the agenda, even when many edits share a timestamp.
    pub async fn history_page(
        &self,
        target: ItemRef,
        before: Option<i64>,
        limit: u16,
    ) -> Result<RevisionPage> {
        if !(1..=128).contains(&limit) {
            return Err("Choose a page size from 1 to 128.".into());
        }
        let key = match target.key() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let reply = match self
            .request(Request::History {
                key,
                before,
                limit: Some(limit + 1),
            })
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Reply::History(values) = reply else {
            return Err(Fault::Failed);
        };
        let count = usize::from(limit);
        let next = if values.len() > count {
            values.get(count - 1).map(|pair| pair.0)
        } else {
            None
        };
        let rows = values
            .into_iter()
            .take(count)
            .map(|(cursor, item)| Revision {
                cursor,
                when_ms: millis(item.at),
                label: item.label,
                author: item.author.to_string(),
                conflict: item.conflict,
            })
            .collect();
        Ok(RevisionPage { rows, next })
    }
}
