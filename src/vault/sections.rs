//! Resolve layout after keyset paging. Reordering this bounded page must
//! never change the continuation or introduce another membership lookup.
use crate::error::SillokError as Error;
use jiff::{civil::Date, tz::TimeZone};
use rusqlite::{Connection, params};
use sillok_core::{
    client::{Card, Pane, Query, Ref},
    task::Status,
    view::Grouping,
};
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd)]
enum Key {
    Archive(Uuid),
    Parent(Ref),
    Day(Date),
    Status(u8),
    Other,
}

/// Apply saved grouping or the default Upcoming day groups. The caller
/// already validated the definition and restricted the rows to members.
pub(super) fn arrange(
    conn: &Connection,
    query: &Query,
    zone: &TimeZone,
    items: &mut [Card],
) -> Result<Option<bool>, Error> {
    let (group, compact) = if let Some(key) = query.view {
        let (raw,dense)=match conn.query_row("SELECT json_extract(CAST(ledger_body AS TEXT),'$.change.view.group'),
            json_extract(CAST(ledger_body AS TEXT),'$.change.view.compact') FROM saved_view JOIN ledger
            ON ledger_archive_id=saved_view_archive_id AND ledger_id=saved_view_version
            WHERE saved_view_archive_id=?1 AND saved_view_id=?2",
            params![key.archive,key.item],|row|<(String,bool)>::try_from(row)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let group = match serde_json::from_value::<Grouping>(serde_json::Value::String(raw)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        (group, Some(dense))
    } else {
        (Grouping::None, None)
    };
    let group = match (group, query.pane) {
        (Grouping::None, Pane::Upcoming) => Grouping::Day,
        (Grouping::None, _) => return Ok(compact),
        (v, _) => v,
    };
    let key = |card: &Card| match group {
        Grouping::Archive => Key::Archive(card.key.archive),
        Grouping::Parent => match card.parent {
            Some(item) => Key::Parent(Ref {
                archive: card.key.archive,
                item,
            }),
            None => Key::Other,
        },
        Grouping::Day => match card.next {
            Some(v) => Key::Day(zone.to_datetime(v.slot.when).date()),
            None => match card.due {
                Some(day) => Key::Day(day),
                None => Key::Other,
            },
        },
        Grouping::Status => Key::Status(match card.status {
            Status::Open => 0,
            Status::Active => 1,
            Status::Blocked => 2,
            Status::Completed => 3,
        }),
        Grouping::None => Key::Other,
    };
    // Stable within each section, preserving the day and chronological order.
    items.sort_by_cached_key(key);
    let mut labels = if matches!(group, Grouping::Archive | Grouping::Parent) {
        let names = match labels(conn, items, group) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        names
    } else {
        BTreeMap::new()
    };
    let mut previous = None;
    for card in items {
        let current = key(card);
        if previous == Some(current) {
            continue;
        }
        previous = Some(current);
        let label = match current {
            Key::Archive(id) => labels.remove(&Ref {
                archive: id,
                item: Uuid::nil(),
            }),
            Key::Parent(parent) => labels.remove(&parent),
            _ => None,
        };
        card.section = Some(match (current, label) {
            (_, Some(name)) => name,
            (Key::Archive(_), _) => "Archive".into(),
            (Key::Parent(_), _) => "Parent".into(),
            (Key::Day(date), _) => date.to_string(),
            (Key::Status(0), _) => "Open".into(),
            (Key::Status(1), _) => "Active".into(),
            (Key::Status(2), _) => "Blocked".into(),
            (Key::Status(_), _) => "Completed".into(),
            (Key::Other, _) if group == Grouping::Day => "No date".into(),
            (Key::Other, _) => "No parent".into(),
        });
    }
    Ok(compact)
}

/// Parent titles can be outside the filtered page. Load them together
/// with an archive-qualified join, never by unscoped item ID.
fn labels(
    conn: &Connection,
    cards: &[Card],
    group: Grouping,
) -> Result<BTreeMap<Ref, String>, Error> {
    let keys = cards
        .iter()
        .filter_map(|card| match group {
            Grouping::Archive => Some((card.key.archive, None)),
            _ => card.parent.map(|id| (card.key.archive, Some(id))),
        })
        .collect::<Vec<_>>();
    let data = match serde_json::to_string(&keys) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut stmt=match conn.prepare_cached("WITH keys(a,p) AS (SELECT DISTINCT unhex(json_extract(value,'$[0]'),'-'),
        unhex(json_extract(value,'$[1]'),'-') FROM json_each(?1))
        SELECT a,p,CASE WHEN p IS NULL THEN archive_name ELSE substr(item_title,1,128) END
        FROM keys JOIN archive ON archive_id=a LEFT JOIN item ON item_archive_id=a AND item_id=p AND item_reason IS NULL") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let rows = match stmt.query_map([data], |row| {
        <(Uuid, Option<Uuid>, Option<String>)>::try_from(row)
    }) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut names = BTreeMap::new();
    for row in rows {
        let (archive, parent, label) = match row {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let item = match parent {
            Some(id) => id,
            None => Uuid::nil(),
        };
        if let Some(name) = label {
            names.insert(Ref { archive, item }, name);
        }
    }
    Ok(names)
}
