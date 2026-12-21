//! Cross the FFI boundary once with a bounded day and optional adjacent timeline.
use super::{
    browse::{Activity, Agenda, Browse, Moment, cursor, occasion, row},
    error::{Fault, Result},
    gate::Mobile,
};
use sillok::local::api::{Reply, Request};
use sillok_core::schedule::clock::millis;

#[uniffi::export(async_runtime = "tokio")]
impl Mobile {
    /// One FFI round trip per page, including the adjacent timeline.
    pub async fn agenda(&self, browse: Browse) -> Result<Agenda> {
        self.agenda_page(browse, 48).await
    }

    /// Size is a local presentation preference. Preserve the existing agenda method for older callers.
    pub async fn agenda_page(&self, browse: Browse, limit: u16) -> Result<Agenda> {
        if !(1..=128).contains(&limit) {
            return Err("Choose a page size from 1 to 128.".into());
        }
        let mut query = match browse.query() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        query.limit = limit;
        let reply = match self.request(Request::Page(query)).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Reply::Page(page) = reply else {
            return Err(Fault::Failed);
        };
        let rows = match page.items.into_iter().map(row).collect::<Result<Vec<_>>>() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let cursor = match cursor(page.next) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut timeline = Vec::with_capacity(page.timeline.len());
        for tick in page.timeline {
            let slot = match occasion(tick.planned) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            timeline.push(Moment {
                activity: tick.activity.map(|event| Activity {
                    operation: event.operation.to_string(),
                    author: event.author.to_string(),
                    version: event.version.to_string(),
                    conflict: event.conflict,
                }),
                can_undo: tick.can_undo,
                actual_ms: tick.planned.and_then(|value| value.actual).map(millis),
                finished: tick.finished.map(|v| v.to_string()),
                archive: tick.key.archive.to_string(),
                item: tick.key.item.to_string(),
                when_ms: millis(tick.when),
                label: tick.label,
                slot,
            });
        }
        let travel = match page
            .travel
            .map(crate::travel::TravelPrompt::new)
            .transpose()
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Agenda {
            empty: page.empty.map(|hint| super::browse::EmptyList {
                title: hint.title,
                detail: hint.detail,
            }),
            compact: page.compact == Some(true),
            refresh_ms: page.refresh_ms,
            travel,
            generation: page.generation,
            rows,
            timeline,
            cursor,
            condensed: page.condensed,
            pending: page.pending,
            conflicts: page.conflicts,
            last_sync: page.last_sync,
        })
    }
}
