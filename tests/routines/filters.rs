//! Private filters may span multiple archives, but category identity never does.
use super::{Change, Error, Item, Mutation, Ref, Timestamp, Uuid, setup};
use sillok_core::{
    client::{Pane, Query},
    task::{Category, Label},
    view::{Grouping, Predicate, View},
};

/// IDs previously copied from the same source can occur twice on a profile.
#[test]
fn private_category_exclusion_is_scoped_and_fails_closed() -> Result<(), Error> {
    let tmp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let now = match "2026-03-04T07:58:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (mut vault, _, _) = match setup(&tmp.path().join("groups.db"), now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let personal = vault.personal();
    let shared = match vault.add_archive("Studio", true) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let tag = Uuid::now_v7();
    let base = Uuid::now_v7();
    let item_id = Uuid::now_v7();
    let label = match Label::try_new("Home") {
        Ok(value) => value,
        Err(_) => return Err(sillok_core::Error::Reference.into()),
    };
    for archive in [personal, shared] {
        let category = Category {
            id: tag,
            name: label.clone(),
            parent: None,
            icon: String::new(),
            accent: None,
            position: 1,
        };
        let item = Box::new(Item {
            id: item_id,
            title: "Cross-archive".into(),
            categories: vec![tag],
            ..Item::default()
        });
        match vault.commit(
            archive,
            vec![
                Mutation {
                    id: base,
                    change: Change::Group {
                        base: None,
                        category,
                    },
                },
                Mutation {
                    id: Uuid::now_v7(),
                    change: Change::Save { base: None, item },
                },
            ],
            now,
        ) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let key = Ref {
        archive: personal,
        item: Uuid::now_v7(),
    };
    let view = View {
        id: key.item,
        name: label,
        all: vec![],
        any: vec![Predicate::Archive(personal), Predicate::Archive(shared)],
        exclude: vec![Predicate::Category(tag)],
        compact: false,
        position: 1,
        group: Grouping::Archive,
    };
    let filter = Mutation {
        id: Uuid::now_v7(),
        change: Change::Filter { base: None, view },
    };
    match vault.commit(personal, vec![filter], now) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let mut query = Query::today(jiff::civil::date(2026, 3, 4), "UTC".into());
    query.view = Some(key);
    query.text = "Cross-archive".into();
    query.pane = Pane::All;
    let page = match vault.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.compact, Some(false));
    assert!(
        page.items
            .iter()
            .all(|row| row.section.as_deref() == Some("Studio"))
    );
    assert!(page.items.iter().all(|card| card.key.archive == shared));
    let deletion = Mutation {
        id: Uuid::now_v7(),
        change: Change::Ungroup {
            base,
            category: tag,
        },
    };
    match vault.commit(personal, vec![deletion], now) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    assert!(matches!(
        vault.page(&query, now),
        Err(Error::Domain(sillok_core::Error::Reference))
    ));
    Ok(())
}
