//! Candidate filtering may change query cost, never the authorized result set.
use super::{profile::Vault, search_index, work_fixtures::fixture};
use crate::error::SillokError as Error;
use jiff::Timestamp;
use sillok_core::{
    client::{Mutation, Pane, Query, SearchArea},
    task::{Category, Change, Item, Label},
};
use uuid::Uuid;

/// Query through the real page decoder to cover bind order, joins and paging.
fn titles(vault: &Vault, term: &str, area: SearchArea) -> Result<Vec<String>, Error> {
    let mut query = Query::today(jiff::civil::date(2026, 12, 20), "UTC".into());
    query.archive = Some(vault.personal());
    query.pane = Pane::Search;
    query.text = term.into();
    query.area = area;
    let page = match vault.page(&query, Timestamp::UNIX_EPOCH) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(page.items.into_iter().map(|r| r.title).collect())
}

/// A group rename never has to rewrite all its members' documents.
fn group(id: Uuid, version: Uuid, base: Option<Uuid>, name: &str) -> Result<Mutation, Error> {
    let name = match Label::try_new(name) {
        Ok(value) => value,
        Err(_) => return Err(sillok_core::Error::Reference.into()),
    };
    let category = Category {
        id,
        name,
        parent: None,
        icon: String::new(),
        accent: None,
        position: 0,
    };
    Ok(Mutation {
        id: version,
        change: Change::Group { base, category },
    })
}

/// The original and replacement title overlap other columns intentionally.
fn make(id: Uuid, label: Uuid, base: Option<Uuid>, title: &str) -> Mutation {
    let item = Box::new(Item {
        id,
        title: title.into(),
        categories: vec![label],
        tags: vec!["valley".into(), "Orange".into()],
        note: Some("Field notes".into()),
        ..Item::default()
    });
    Mutation {
        id: Uuid::now_v7(),
        change: Change::Save { base, item },
    }
}

#[test]
fn search_agrees_before_and_after_indexing_edits_and_eviction() -> Result<(), Error> {
    let (_dir, mut vault, _) = match fixture() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let first = Uuid::now_v7();
    let label = Uuid::now_v7();
    let doc = Uuid::now_v7();
    let name = "Cafe\u{301} · ΚΑΛΗΜΈΡΑ · a\"b *OR*";
    let category = match group(label, first, None, "Azalea") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let item = make(doc, label, None, name);
    let base = item.id;
    let archive = vault.personal();
    match vault.commit(archive, vec![category, item], Timestamp::UNIX_EPOCH) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    for indexed in [false, true] {
        if indexed {
            match search_index::flush(&vault.conn) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        for term in [
            "café",
            "Cafe",
            "Καλημέρα",
            "a\"b",
            "*OR*",
            "all",
            "Ora",
            "Azal",
            "a",
        ] {
            let result = match titles(&vault, term, SearchArea::Summary) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            assert_eq!(result, [name], "{term}");
        }
        let plain = match titles(&vault, "notes", SearchArea::Summary) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert!(plain.is_empty());
        let notes = match titles(&vault, "NOTES", SearchArea::Notes) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(notes, [name]);
    }
    let category = match group(label, Uuid::now_v7(), Some(first), "Marigold") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match vault.commit(archive, vec![category], Timestamp::UNIX_EPOCH) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let renamed = match titles(&vault, "marigold", SearchArea::Summary) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(renamed, [name]);
    let removed = match titles(&vault, "Azal", SearchArea::Summary) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(removed.is_empty());

    let replacement = make(doc, label, Some(base), "Orchid");
    match vault.commit(archive, vec![replacement], Timestamp::UNIX_EPOCH) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    for indexed in [false, true] {
        if indexed {
            match search_index::flush(&vault.conn) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        let updated = match titles(&vault, "chid", SearchArea::Summary) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(updated, ["Orchid"]);
        let removed = match titles(&vault, "Cafe", SearchArea::Summary) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert!(removed.is_empty());
    }
    let active =
        match vault
            .conn
            .query_row("SELECT search_budget_active FROM search_budget", [], |r| {
                r.get::<_, bool>(0)
            }) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
    assert!(active);
    match vault
        .conn
        .execute("UPDATE search_budget SET search_budget_pages=999999", [])
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match vault
        .conn
        .execute("UPDATE item SET item_title=item_title", [])
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match search_index::flush(&vault.conn) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let active =
        match vault
            .conn
            .query_row("SELECT search_budget_active FROM search_budget", [], |r| {
                r.get::<_, bool>(0)
            }) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
    assert!(!active);
    let fallback = match titles(&vault, "orchid", SearchArea::Summary) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(fallback, ["Orchid"]);
    Ok(())
}
