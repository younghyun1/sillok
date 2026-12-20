//! Current-state task materialization without history joins.
use crate::{error::SillokError as Error, vault::detail};
use rusqlite::Row;
use sillok_core::{
    Error as Domain,
    task::{Item, Kind, Status},
};
use uuid::Uuid;
/// A single indexed read obtains normalized tags and category links even for a restored task.
pub(super) fn read_item(row: &Row<'_>) -> Result<(Uuid, Item), Error> {
    type Fields = (
        Uuid,
        Uuid,
        String,
        String,
        Option<String>,
        Option<String>,
        String,
        Option<Uuid>,
        Option<String>,
        String,
        Option<u32>,
        String,
        String,
    );
    let (id, version, kind, title, purpose, note, status, parent, date, icon, accent, tags, links) =
        match Fields::try_from(row) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
    let kind = match kind.as_str() {
        "task" => Kind::Task,
        "objective" => Kind::Objective,
        _ => return Err(Domain::Reference.into()),
    };
    let status = match status.as_str() {
        "open" => Status::Open,
        "active" => Status::Active,
        "blocked" => Status::Blocked,
        "completed" => Status::Completed,
        _ => return Err(Domain::Reference.into()),
    };
    let due = match detail::parse_due(date.as_deref()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let tags = match serde_json::from_str(&tags) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let categories = match serde_json::from_str(&links) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok((
        version,
        Item {
            id,
            kind,
            title,
            purpose,
            note,
            status,
            parent,
            due,
            tags,
            categories,
            icon,
            accent,
        },
    ))
}
