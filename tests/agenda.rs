//! One combined local view with explicitly scoped archives, categories and keyset positions.

use jiff::Timestamp;
use sillok::{
    error::SillokError as Error,
    vault::{migration, profile::Vault},
};
use sillok_core::{
    client::{Mutation, Pane, Query, Ref},
    task::{Category, Change, Item, Label},
};
use sillok_wire::{box_key::Cost, local::Kit};
use uuid::Uuid;

#[test]
fn identical_ids_in_two_archives_are_not_combined() -> Result<(), Error> {
    let tmp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let path = tmp.path().join("items.db");
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let password = "a long synthetic view password";
    match migration::enroll(&path, password, &kit, false, Cost::PORTABLE) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let mut vault = match Vault::unlock(&path, password) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let shared = match vault.add_archive("Household", true) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let item = Uuid::now_v7();
    let group = Uuid::now_v7();
    let now = match "2026-03-04T07:58:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    for (archive, title) in [(vault.personal(), "Private"), (shared, "Common")] {
        let mut categories = Vec::new();
        let mut events = Vec::new();
        if archive == shared {
            let name = match Label::try_new("Zürich errands") {
                Ok(value) => value,
                Err(_) => return Err(Error::invalid("label", "fixture")),
            };
            let category = Category {
                id: group,
                name,
                icon: String::new(),
                accent: None,
                parent: None,
                position: 0,
            };
            categories.push(group);
            events.push(Mutation {
                id: Uuid::now_v7(),
                change: Change::Group {
                    base: None,
                    category,
                },
            });
        }
        let item = Box::new(Item {
            id: item,
            title: title.into(),
            note: (archive == shared).then(|| "Rare note".into()),
            categories,
            ..Item::default()
        });
        events.push(Mutation {
            id: Uuid::now_v7(),
            change: Change::Save { base: None, item },
        });
        match vault.commit(archive, events, now) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let mut query = Query::today(jiff::civil::date(2026, 3, 4), "UTC".into());
    query.text = "ZU\u{308}RICH".into();
    let category_match = match vault.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(category_match.items.len(), 1);
    assert_eq!(
        category_match.items.first().map(|c| c.key.archive),
        Some(shared)
    );
    query.text = "rare note".into();
    let titles = match vault.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(titles.items.is_empty());
    query.area = sillok_core::client::SearchArea::Notes;
    let notes = match vault.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(notes.items.len(), 1);
    query.area = sillok_core::client::SearchArea::Summary;
    query.text.clear();
    query.limit = 1;
    let first = match vault.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(first.next.is_some());
    query.after = first.next;
    let second = match vault.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(second.items.len(), 1);
    assert_ne!(
        first.items.first().map(|c| c.key),
        second.items.first().map(|c| c.key)
    );
    query.after = None;
    query.category = Some(group);
    let filtered = match vault.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let key = Ref {
        archive: shared,
        item,
    };
    assert_eq!(filtered.items.first().map(|c| c.key), Some(key));
    query.archive = Some(vault.personal());
    let empty = match vault.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(empty.items.is_empty());
    match vault.draft(key, "Unsubmitted", now) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let local = match vault.resume(key) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(local.map(|d| d.content), Some("Unsubmitted".into()));
    query.pane = Pane::Insights;
    let report = match vault.report(&query, 91, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(report.days.len(), 91);
    assert_eq!(report.hours.len(), 168);
    let desktop = Ref {
        archive: vault.personal(),
        item: Uuid::from_u128(1),
    };
    let web = Ref {
        archive: vault.personal(),
        item: Uuid::from_u128(0x5a5f67520902478da44e401ce4756772),
    };
    let editor = serde_json::json!({"key":key,"title":"Private draft"}).to_string();
    let browser = serde_json::json!({"editor":{"key":key}}).to_string();
    match vault.draft(desktop, &editor, now) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match vault.draft(web, &browser, now) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match vault.withdraw(shared, now) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let desktop_copy = match vault.resume(desktop) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let web_copy = match vault.resume(web) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(desktop_copy.is_none() && web_copy.is_none());
    assert!(vault.draft(desktop, &editor, now).is_err());
    assert!(vault.draft(web, &browser, now).is_err());
    Ok(())
}
