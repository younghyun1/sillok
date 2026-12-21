//! Day history and per-item history have different orders and independent page limits.
use super::{report::Span, work_fixtures::fixture};
use crate::error::SillokError as Error;
use jiff::{SignedDuration, civil::date};
use sillok_core::{
    client::{Cursor, Mutation, Pane, Query, Ref},
    task::{Change, Item},
};
use std::collections::BTreeSet;
use uuid::Uuid;

fn edit(id: u128, item: Uuid, base: Option<u128>, text: &str) -> Mutation {
    Mutation {
        id: Uuid::from_u128(id),
        change: Change::Save {
            base: base.map(Uuid::from_u128),
            item: Box::new(Item {
                id: item,
                title: text.into(),
                ..Item::default()
            }),
        },
    }
}

fn query() -> Query {
    let mut query = Query::today(date(2026, 11, 1), "America/Denver".into());
    query.pane = Pane::Journal;
    query
}

/// Hundreds of edits to one task in the same millisecond span the rail and both history page sizes.
#[test]
fn every_change_can_be_read_past_the_rail_limit() -> Result<(), Error> {
    let (_dir, mut vault, _session) = match fixture() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let item = Uuid::now_v7();
    let archive = vault.personal();
    let mut query = query();
    let span = match Span::new(&query, 1) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let now = span.from;
    let mut prior = None;
    for (start, end) in [(1, 120), (121, 240), (241, 259)] {
        let mut batch = Vec::new();
        for n in start..=end {
            batch.push(edit(n, item, prior, "Draft"));
            prior = Some(n);
        }
        match vault.commit(archive, batch, now) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    query.limit = 17;
    let mut seen = Vec::new();
    for _ in 0..16 {
        let page = match vault.page(&query, now) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert!(!page.condensed && page.items.is_empty() && page.timeline.len() <= 17);
        for tick in &page.timeline {
            let Some(info) = tick.activity else {
                return Err(sillok_core::Error::Reference.into());
            };
            assert_eq!(info.version, Uuid::from_u128(259));
            assert_eq!(info.author, vault.account());
            assert_eq!(tick.key, Ref { archive, item });
            assert!(!tick.can_undo && !info.conflict && tick.finished.is_none());
            seen.push(info.operation.as_u128());
        }
        query.after = page.next;
        if query.after.is_none() {
            break;
        }
    }
    assert_eq!(seen, (1..=259).rev().collect::<Vec<_>>());
    let key = Ref { archive, item };
    for invalid in [0, 130, u16::MAX] {
        assert!(vault.history_slice(key, None, invalid).is_err());
    }
    let first = match vault.history_slice(key, None, 17) {
        Ok(rows) => rows,
        Err(error) => return Err(error),
    };
    assert_eq!(first.len(), 17);
    let following = match vault.history_slice(key, first.get(15).map(|row| row.0), 129) {
        Ok(rows) => rows,
        Err(error) => return Err(error),
    };
    assert_eq!(following.len(), 129);
    assert_eq!(
        following.first().map(|row| row.0),
        first.last().map(|row| row.0)
    );
    let mut before = None;
    let mut events = Vec::new();
    for _ in 0..3 {
        let rows = match vault.history(key, before) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        before = rows.last().map(|(id, _)| *id);
        events.extend(rows.into_iter().map(|(_, entry)| entry.id.as_u128()));
    }
    assert_eq!(events, seen);
    for n in [16, 2, 12, 1, u32::MAX] {
        query.number = Some(n);
        let direct = match vault.page(&query, now) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let history = match vault.history_page(key, n, query.limit) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let pagination = sillok_core::paging::Pagination::new(259, 17, n);
        assert_eq!(direct.pagination, Some(pagination));
        assert_eq!(history.pagination, pagination);
        let expected = seen
            .iter()
            .skip((pagination.number as usize - 1) * 17)
            .take(17)
            .copied();
        assert!(
            direct
                .timeline
                .iter()
                .filter_map(|t| t.activity.map(|a| a.operation.as_u128()))
                .eq(expected.clone())
        );
        assert!(
            history
                .rows
                .iter()
                .map(|(_, e)| e.id.as_u128())
                .eq(expected)
        );
        assert_eq!(direct.next.is_none(), n >= 16);
    }
    query.number = None;
    assert!(vault.history_page(key, 0, 1).is_err());
    assert!(vault.history_page(key, 1, 129).is_err());
    let empty = match vault.history(key, Some(i64::MIN)) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(empty.is_empty());
    for pane in [Pane::Today, Pane::History] {
        query.pane = pane;
        let page = match vault.page(&query, now) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert!(page.condensed);
        assert_eq!(page.timeline.len(), 256);
        assert!(
            page.timeline
                .iter()
                .all(|t| t.activity.is_none() && t.label.starts_with("Edited"))
        );
    }
    Ok(())
}

/// Rebasing by day must not lose activity at a repeated hour or include the next midnight.
#[test]
fn civil_window_and_scoped_tie_breaker_are_total() -> Result<(), Error> {
    let (_dir, mut vault, _session) = match fixture() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut query = query();
    let span = match Span::new(&query, 1) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(
        span.until.as_millisecond() - span.from.as_millisecond(),
        25 * 3_600_000
    );
    let item = Uuid::now_v7();
    let first = match span.from.checked_add(SignedDuration::from_mins(90)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let second = match first.checked_add(SignedDuration::from_hours(1)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(span.zone.to_datetime(first), span.zone.to_datetime(second));
    let personal = vault.personal();
    let work = vault.work();
    for archive in [personal, work] {
        match vault.commit(archive, vec![edit(31, item, None, "Event")], first) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    match vault.commit(personal, vec![edit(32, item, Some(31), "Revision")], second) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match vault.commit(
        personal,
        vec![edit(33, item, Some(32), "Finished")],
        span.until,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    query.limit = 1;
    let mut seen = BTreeSet::new();
    for _ in 0..3 {
        let page = match vault.page(&query, second) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let [tick] = page.timeline.as_slice() else {
            return Err(sillok_core::Error::Reference.into());
        };
        assert!(seen.insert((tick.key.archive, tick.when)));
        query.after = page.next;
    }
    assert!(query.after.is_none());
    assert_eq!(
        seen,
        BTreeSet::from([(work, first), (personal, first), (personal, second)])
    );
    query.limit = 12;
    query.text = "finished".into();
    let page = match vault.page(&query, second) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(page.timeline.len(), 2);
    query.text.clear();
    query.archive = Some(work);
    let work_page = match vault.page(&query, second) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(work_page.timeline.len(), 1);
    query.after = Some(Cursor::Item {
        lane: 1,
        updated: 0,
        key: Ref {
            archive: work,
            item,
        },
    });
    assert!(vault.page(&query, second).is_err());
    query.after = Some(Cursor::Activity {
        at: span.until.as_millisecond(),
        operation: item,
        archive: work,
    });
    assert!(vault.page(&query, second).is_err());
    query.pane = Pane::History;
    assert!(vault.page(&query, second).is_err());
    Ok(())
}
