//! Policy cases use synthetic values and never open a helper.
use super::cache::{Cache, Content};
use jiff::{Timestamp, civil::date};
use sillok_core::client::{Page, Pane, Query, Report};

/// Create one empty page with a known schedule boundary.
fn page() -> Content {
    Content::Page(Page {
        pagination: None,
        empty: None,
        compact: None,
        travel: None,
        refresh_ms: Some(1000),
        generation: 42,
        items: vec![],
        next: None,
        pending: 0,
        conflicts: 0,
        last_sync: None,
        destinations: 0,
        timeline: vec![],
        condensed: false,
    })
}

#[test]
fn moving_a_view_respects_generations_and_clock_boundaries() -> Result<(), jiff::Error> {
    let mut cache = Cache::default();
    let mut query = Query::today(date(2026, 1, 1), "UTC".into());
    let now = match Timestamp::from_millisecond(100) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let expired = match Timestamp::from_millisecond(1000) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let past = match Timestamp::from_millisecond(99) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    for i in 0..44 {
        query.text = i.to_string();
        cache.loaded(&query, 0, now);
        cache.store(page());
    }
    assert_eq!(cache.bounds().2, 32);
    query.text = "2".into();
    assert!(!cache.candidate(&query, 0, 42, now));
    query.text = "42".into();
    assert!(cache.candidate(&query, 0, 42, now));
    assert!(matches!(
        cache.take(&query, 0, 42, now),
        Some(Content::Page(_))
    ));
    assert!(!cache.candidate(&query, 0, 42, now));
    cache.loaded(&query, 0, now);
    cache.store(page());
    assert!(!cache.candidate(&query, 0, 43, now));
    assert_eq!(cache.bounds().2, 0);
    for time in [past, expired] {
        cache.loaded(&query, 0, now);
        cache.store(page());
        assert!(!cache.candidate(&query, 0, 42, time));
    }
    Ok(())
}

#[test]
fn reports_charge_reserved_capacity_and_share_the_page_budget() {
    let mut cache = Cache::default();
    let mut query = Query::today(date(2026, 1, 1), "UTC".into());
    let now = Timestamp::UNIX_EPOCH;
    query.pane = Pane::Insights;
    for days in 1..=20 {
        cache.loaded(&query, days, now);
        cache.store(Content::Report(Report {
            refresh_ms: None,
            generation: 2,
            days: Vec::with_capacity(366),
            hours: vec![],
            amounts: vec![],
            incomplete: false,
            chores: Default::default(),
            next: None,
        }));
    }
    assert_eq!(cache.bounds().3, 16);
    assert!(cache.bounds().0 >= 16 * 366 * std::mem::size_of::<sillok_core::client::Day>());
    assert!(!cache.candidate(&query, 3, 2, now));
    assert!(cache.candidate(&query, 20, 2, now));
    query.pane = Pane::Search;
    for i in 0..15 {
        query.text = i.to_string();
        cache.loaded(&query, 0, now);
        let mut value = page();
        if let Content::Page(p) = &mut value {
            p.timeline = Vec::with_capacity(1800);
        }
        cache.store(value);
        assert!(cache.bounds().0 <= 8 * 1024 * 1024);
    }
    cache.clear();
    assert_eq!(cache.bounds(), (0, 0, 0, 0));
}
