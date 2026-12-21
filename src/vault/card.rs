//! Decode one task projection without loading a ledger event.
use super::detail;
use crate::error::SillokError as Error;
use rusqlite::Row;
use sillok_core::{
    analytics::Summary,
    client::{Card, Ref},
};

/// A child reached by disclosure uses its visible parent. Independent rows read a scoped label.
pub(super) enum Parent {
    Attached,
    Lookup,
}

/// Decode directly into the owned page. The view borrows these strings.
pub(super) fn decode(row: &Row<'_>, relation: Parent) -> Result<Card, Error> {
    let archive = match row.get(0) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let item = match row.get(1) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let version = match row.get(2) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let title = match row.get(3) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let icon = match row.get(4) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let accent = match row.get(5) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let date: Option<String> = match row.get(6) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let due = match detail::parse_due(date.as_deref()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let parent_title: Option<String> = match relation {
        Parent::Attached => None,
        Parent::Lookup => match row.get(18) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        },
    };
    let parent = if matches!(relation, Parent::Attached) || parent_title.is_some() {
        match row.get(7) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        }
    } else {
        None
    };
    let objective = match row.get(8) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let completed = match row.get(9) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let trashed = match row.get(10) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let recurring = match row.get(11) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let updated = match row.get(12) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let alert = match row.get(13) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let muted = match row.get(14) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let scheduled = match row.get(15) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let editable = match row.get(16) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let status_value: String = match row.get(17) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let status = match status_value.as_str() {
        "active" => sillok_core::task::Status::Active,
        "open" => sillok_core::task::Status::Open,
        "blocked" => sillok_core::task::Status::Blocked,
        "completed" => sillok_core::task::Status::Completed,
        _ => return Err(sillok_core::Error::Invalid("item status").into()),
    };
    Ok(Card {
        section: None,
        agenda_rank: None,
        status,
        key: Ref { archive, item },
        version,
        title,
        icon,
        accent,
        due,
        parent,
        parent_title,
        node: None,
        objective,
        completed,
        trashed,
        recurring,
        scheduled,
        editable,
        amount: 1,
        early: 0,
        next: None,
        updated,
        alert,
        muted,
        summary: Summary::default(),
    })
}
