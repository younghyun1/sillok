//! Keyset paging over authorized projections. No remote reads or full event hydration.

use super::{card, profile::Vault, report::Span, selection::Selection, visible};
use crate::error::SillokError as Error;
use jiff::Timestamp;
use rusqlite::{Connection, params_from_iter};
use sillok_core::client::{Card, Cursor, Page, Pane, Query};
use uuid::Uuid;

pub(super) const COLUMNS:&str="SELECT item_archive_id,item_id,item_version,item_title,item_icon,item_accent,item_due,
    item_parent_id,item_kind='objective',item_status='completed',item_reason IS NOT NULL,
    coalesce(schedule_frequency<>'once',0),item_updated_ms,coalesce(preference_enabled,0),muted_item_id IS NOT NULL,coalesce(schedule_enabled,0),
    member_role IN ('editor','owner'),item_status";

/// Only rows outside an expanded branch need a separate parent label.
pub(super) const PARENT_TITLE: &str = ",
    (SELECT substr(p.item_title,1,96) FROM item p WHERE p.item_archive_id=item.item_archive_id
     AND p.item_id=item.item_parent_id AND p.item_reason IS NULL)";

impl Vault {
    /// A response has one consistent local generation, including the outbox and timeline.
    pub fn page(&self, query: &Query, now: Timestamp) -> Result<Page, Error> {
        if let Some(outline) = &query.outline
            && (!query.supports_outline()
                || !outline.valid()
                || (outline.preview && query.pane != Pane::Today))
        {
            return Err(sillok_core::Error::Invalid("task outline").into());
        }
        let generation = match self.generation() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let span = match Span::new(query, if query.pane == Pane::Upcoming { 366 } else { 1 }) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let (pagination, start, boundary) = match query.number {
            None => (None, query.after, None),
            Some(number) => match super::numbered::seek(self, query, &span, now, number) {
                Ok(position) => (Some(position.info), position.after, position.refresh),
                Err(error) => return Err(error),
            },
        };
        let visible::Slice {
            mut refresh_ms,
            mut items,
            timeline,
            next,
            condensed,
        } = match visible::collect(self, query, &span, now, start) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if let Some(at) = boundary
            && refresh_ms.is_none_or(|prior| at < prior)
        {
            refresh_ms = Some(at);
        }
        let (pending, conflicts, last_sync, destinations) =
            match health(&self.conn, self.account, query.archive) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
        let travel = match self.suggestion(query, now) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if let Some(value) = &travel {
            for at in [Some(value.request.next_ms), value.previous_ms]
                .into_iter()
                .flatten()
            {
                if at > now.as_millisecond() && refresh_ms.is_none_or(|v| at < v) {
                    refresh_ms = Some(at);
                }
            }
        }
        let compact = match super::sections::arrange(&self.conn, query, &span.zone, &mut items) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let empty = (items.is_empty() && !matches!(query.pane, Pane::Journal | Pane::Insights))
            .then(|| {
                Box::new(sillok_core::empty::Message::for_timeline(
                    query,
                    next.is_some(),
                    &timeline,
                ))
            });
        Ok(Page {
            pagination,
            empty,
            compact,
            refresh_ms,
            travel,
            generation,
            items,
            next: if pagination.is_some_and(|p| p.number == p.pages) {
                None
            } else {
                next
            },
            pending,
            conflicts,
            last_sync,
            destinations,
            timeline,
            condensed,
        })
    }

    /// Load at most one extra row to decide whether to issue a cursor.
    pub(crate) fn cards(
        &self,
        query: &Query,
        after: Option<Cursor>,
        limit: u16,
    ) -> Result<(Vec<Card>, Option<Cursor>), Error> {
        let select =
            match Selection::new(&self.conn, query, self.account, self.personal, after, limit) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
        self.load_cards(select, limit)
    }

    /// The renderer and reports use independent cursor orders but decode one projection.
    pub(super) fn load_cards(
        &self,
        select: Selection,
        limit: u16,
    ) -> Result<(Vec<Card>, Option<Cursor>), Error> {
        let rank = if select.agenda { ",day_rank" } else { "" };
        let sql = format!("{COLUMNS}{PARENT_TITLE}{rank}{}", select.sql);
        let mut stmt = match self.conn.prepare_cached(&sql) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut rows = match stmt.query(params_from_iter(&select.args)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut cards: Vec<Card> = Vec::with_capacity(usize::from(limit));
        loop {
            let next = match rows.next() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let row = match next {
                Some(row) => row,
                None => return Ok((cards, None)),
            };
            if cards.len() == usize::from(limit) {
                let next = cards.last().map(visible::cursor);
                return Ok((cards, next));
            }
            let mut value = match card::decode(row, card::Parent::Lookup) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if select.agenda {
                value.agenda_rank = match row.get(19) {
                    Ok(rank) => Some(rank),
                    Err(error) => return Err(error.into()),
                };
            }
            cards.push(value);
        }
    }
}

/// Report only authorized destinations. No claim about peers is derived from a server receipt.
fn health(
    conn: &Connection,
    account: Uuid,
    archive: Option<Uuid>,
) -> Result<(i64, i64, Option<i64>, i64), Error> {
    let mut stmt=match conn.prepare_cached("WITH allowed AS (SELECT archive_id FROM archive JOIN member ON member_archive_id=archive_id
        AND member_epoch=archive_epoch WHERE member_account_id=?1 AND (?2 IS NULL OR archive_id=?2))
        SELECT coalesce(sum(destination_pending),0),
        (SELECT count(*) FROM review WHERE review_archive_id IN (SELECT archive_id FROM allowed)
        OR ((?2 IS NULL OR review_archive_id=?2) AND EXISTS(SELECT 1 FROM ledger JOIN isolated
        ON isolated_archive_id=ledger_archive_id AND isolated_operation_id=ledger_id JOIN archive ON archive_id=ledger_archive_id
        WHERE ledger_sequence=review_sequence AND ledger_local AND ledger_author_id=?1 AND archive_kind='shared'))),
        min(destination_last_ms),count(*) FROM destination JOIN allowed ON destination_archive_id=archive_id") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match stmt.query(rusqlite::params![account, archive]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let next = match rows.next() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let row = match next {
        Some(row) => row,
        None => return Err(sillok_core::Error::Reference.into()),
    };
    let pending = match row.get(0) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let conflicts = match row.get(1) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let sync = match row.get(2) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let destinations = match row.get(3) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok((pending, conflicts, sync, destinations))
}
