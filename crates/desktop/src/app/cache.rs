//! One session's disposable pages and reports. Moving a result back to the viewport removes it here.

use jiff::Timestamp;
use sillok_core::client::{Page, Pane, Query, Report};
use std::{collections::VecDeque, mem::size_of};

const BYTES: usize = 8 * 1024 * 1024;
const ROWS: usize = 2000;
const PAGES: usize = 32;
const REPORTS: usize = 16;

/// The viewport owns its data. Only a completed result can be parked.
pub(super) enum Content {
    Page(Page),
    Report(Report),
}

/// Query is the one sent for this result. A pending search may already have edited the input.
struct Key {
    query: Query,
    days: u16,
    observed: i64,
}

impl Key {
    /// Time travel invalidates observations even when the new time preceded the next deadline.
    fn matches(&self, query: &Query, days: u16) -> bool {
        self.days == days && self.query == *query
    }
}

#[derive(Default, Clone, Copy)]
struct Usage {
    bytes: usize,
    rows: usize,
    pages: usize,
    reports: usize,
}

/// Capacity includes reserve space from deserialization. Fixed-size elements have no heap children.
fn allocation<T>(values: &Vec<T>) -> usize {
    values.capacity() * size_of::<T>()
}

impl Content {
    /// Charge every owned buffer, including empty allocations and the query.
    fn usage(&self, key: &Key) -> Usage {
        let mut cost = Usage {
            bytes: key.query.zone.capacity() + key.query.text.capacity(),
            ..Usage::default()
        };
        if let Some(outline) = &key.query.outline {
            cost.bytes += allocation(&outline.expanded);
        }
        match self {
            Self::Page(page) => {
                cost.pages = 1;
                cost.rows = page.items.len();
                cost.bytes += allocation(&page.items) + allocation(&page.timeline);
                if let Some(hint) = &page.empty {
                    cost.bytes += size_of::<sillok_core::empty::Message>()
                        + hint.title.capacity()
                        + hint.detail.capacity();
                }
                for row in &page.items {
                    cost.bytes += row.title.capacity() + row.icon.capacity();
                    if let Some(parent) = &row.parent_title {
                        cost.bytes += parent.capacity();
                    }
                    if let Some(title) = &row.section {
                        cost.bytes += title.capacity();
                    }
                }
                for tick in &page.timeline {
                    cost.bytes += tick.label.capacity();
                }
                if let Some(travel) = &page.travel {
                    cost.bytes += travel.title.capacity()
                        + travel.request.zone.capacity()
                        + travel.previous.capacity();
                }
            }
            Self::Report(report) => {
                cost.reports = 1;
                cost.bytes += allocation(&report.days)
                    + allocation(&report.hours)
                    + allocation(&report.amounts)
                    + allocation(&report.chores.rows);
                for chore in &report.chores.rows {
                    cost.bytes += chore.title.capacity() + allocation(&chore.marks);
                }
                for value in &report.amounts {
                    cost.bytes += value.unit.capacity();
                }
            }
        }
        cost
    }

    /// Profile writes, the next meaningful deadline and backward clock movement all invalidate entries.
    fn fresh(&self, generation: i64, now: i64) -> bool {
        let (version, deadline) = match self {
            Self::Page(p) => (p.generation, p.refresh_ms),
            Self::Report(p) => (p.generation, p.refresh_ms),
        };
        generation == version && deadline.is_none_or(|ms| now < ms)
    }
}

struct Entry {
    key: Key,
    value: Content,
    cost: Usage,
}

/// Bounded linear search keeps the query string in one place and needs no secondary index.
#[derive(Default)]
pub struct Cache {
    active: Option<Key>,
    entries: VecDeque<Entry>,
    used: Usage,
    peak: usize,
    hits: u64,
    misses: u64,
    evicted: u64,
}

impl Cache {
    /// Associate the result only after every page has arrived for this revision.
    pub(super) fn loaded(&mut self, query: &Query, days: u16, now: Timestamp) {
        self.active = Some(Key {
            query: query.clone(),
            days,
            observed: now.as_millisecond(),
        });
    }

    /// Do not replace the current view with an older copy of itself during an explicit refresh.
    pub(super) fn leaving(&self, query: &Query, days: u16) -> bool {
        self.active
            .as_ref()
            .is_some_and(|key| !key.matches(query, days))
    }

    /// The displayed rows still belong to this key if a page jump was rejected.
    pub(super) fn restore_page(&self, query: &mut Query) {
        if let Some(active) = &self.active {
            query.limit = active.query.limit;
            query.number = active.query.number;
            query.after = active.query.after;
            query.outline.clone_from(&active.query.outline);
        }
    }

    /// Drop unpinned content without invalidating the selection or touching the durable store.
    pub(super) fn clear(&mut self) {
        self.evicted += self.entries.len() as u64;
        self.entries = VecDeque::new();
        self.active = None;
        self.used = Usage::default();
    }

    /// Include the queue storage even after a previous high-water mark.
    fn bytes(&self) -> usize {
        self.used.bytes + self.entries.capacity() * size_of::<Entry>()
    }

    /// Release all charges when a result is reused or evicted.
    fn remove(&mut self, index: usize) -> Option<Content> {
        let entry = match self.entries.remove(index) {
            Some(v) => v,
            None => return None,
        };
        self.used.bytes -= entry.cost.bytes;
        self.used.rows -= entry.cost.rows;
        self.used.pages -= entry.cost.pages;
        self.used.reports -= entry.cost.reports;
        Some(entry.value)
    }

    /// Evict the oldest unpinned entries until every limit fits, bypassing oversized single results.
    pub(super) fn store(&mut self, value: Content) {
        let key = match self.active.take() {
            Some(key) => key,
            None => return,
        };
        let cost = value.usage(&key);
        if cost.rows > ROWS || cost.bytes + (PAGES + REPORTS) * size_of::<Entry>() > BYTES {
            return;
        }
        if self.entries.capacity() == 0 {
            self.entries = VecDeque::with_capacity(PAGES + REPORTS);
        }
        if let Some(i) = self
            .entries
            .iter()
            .position(|e| e.key.matches(&key.query, key.days))
        {
            self.remove(i);
        }
        while self.bytes() + cost.bytes > BYTES
            || self.used.rows + cost.rows > ROWS
            || self.used.pages + cost.pages > PAGES
            || self.used.reports + cost.reports > REPORTS
        {
            if self.remove(0).is_none() {
                return;
            }
            self.evicted += 1;
        }
        self.used.bytes += cost.bytes;
        self.used.rows += cost.rows;
        self.used.pages += cost.pages;
        self.used.reports += cost.reports;
        self.entries.push_back(Entry { key, value, cost });
        self.peak = self.peak.max(self.bytes());
    }

    /// A candidate still needs a matching authenticated stamp from the local helper.
    pub(super) fn candidate(
        &mut self,
        query: &Query,
        days: u16,
        version: i64,
        now: Timestamp,
    ) -> bool {
        let now = now.as_millisecond();
        let mut found = false;
        for i in (0..self.entries.len()).rev() {
            let entry = &self.entries[i];
            if entry.key.observed > now || !entry.value.fresh(version, now) {
                self.remove(i);
                self.evicted += 1;
            } else if entry.key.matches(query, days) {
                found = true;
            }
        }
        if !found {
            self.misses += 1;
        }
        found
    }

    /// A due boundary or a memory trim may have occurred while awaiting the version.
    pub(super) fn take(
        &mut self,
        query: &Query,
        days: u16,
        version: i64,
        now: Timestamp,
    ) -> Option<Content> {
        let now = now.as_millisecond();
        let i = match self.entries.iter().position(|entry| {
            entry.key.matches(query, days)
                && entry.key.observed <= now
                && entry.value.fresh(version, now)
        }) {
            Some(i) => i,
            None => {
                self.misses += 1;
                return None;
            }
        };
        self.hits += 1;
        self.remove(i)
    }

    /// Retained capacities used in eviction tests.
    #[cfg(test)]
    pub(super) fn bounds(&self) -> (usize, usize, usize, usize) {
        (
            self.bytes(),
            self.used.rows,
            self.used.pages,
            self.used.reports,
        )
    }

    /// Settings expose only capacities and counters.
    pub fn summary(&self) -> String {
        format!(
            "View cache · {} KiB of 8 MiB · {} KiB peak · {} hits · {} misses · {} evictions",
            self.bytes() / 1024,
            self.peak / 1024,
            self.hits,
            self.misses,
            self.evicted
        )
    }
}

/// Report length must not partition the page cache.
pub(super) fn span(query: &Query, days: u16) -> u16 {
    if query.pane == Pane::Insights {
        days
    } else {
        0
    }
}
