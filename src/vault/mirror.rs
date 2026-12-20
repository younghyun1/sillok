//! Convert private GUI edits into the original Work vocabulary, preserving CLI history and day views.

use crate::{
    domain::{
        event::{
            context::WorkContext,
            envelope::{Event, EventBody},
            kind::EventKind,
        },
        id::{EventId, RecordId},
        record::RecordStatus,
        time::Timestamp,
    },
    error::SillokError as Error,
    storage::sqlite::{events, records, writes},
};
use rusqlite::Connection;
use sillok_core::{
    Error as Domain,
    schedule::clock::millis,
    task::{Change, Event as ChangeEvent, Item, Kind, Status},
};

/// A materialized Work event needs its own payload because the old canonical format also survives export.
pub(crate) fn mirror(conn: &Connection, change: &ChangeEvent) -> Result<(), Error> {
    let item = match change.change.item() {
        Some(id) => id,
        None => return Err(Domain::Reference.into()),
    };
    let record_id = RecordId::from_bytes(*item.as_bytes());
    let previous = match records::fetch(conn, record_id) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut kinds = Vec::with_capacity(3);
    match &change.change {
        Change::Save { item, .. } => {
            let parent = item.parent.map(|id| RecordId::from_bytes(*id.as_bytes()));
            match &previous {
                None => {
                    kinds.push(created(item, record_id, parent));
                    if item.note.is_some()
                        || (item.kind == Kind::Objective && item.purpose.is_some())
                    {
                        kinds.push(amend(item, record_id));
                    }
                }
                Some(current) => {
                    if current.parent != parent {
                        kinds.push(EventKind::RecordMoved {
                            record_id,
                            parent_id: parent,
                        });
                    }
                    kinds.push(amend(item, record_id));
                }
            }
        }
        Change::Trash { reason, .. } => kinds.push(EventKind::RecordRetracted {
            record_id,
            reason: reason.to_owned(),
        }),
        Change::Restore { .. } => kinds.push(EventKind::RecordRestored { record_id }),
        _ => return Err(Domain::Invalid("Work change").into()),
    }
    let at = millis(change.recorded);
    let mut recorded = match &previous {
        Some(record) => at.max(record.updated_at.as_millis().saturating_add(1)),
        None => at,
    };
    for (offset, kind) in kinds.into_iter().enumerate() {
        let id = match offset {
            0 => EventId::from_bytes(*change.id.as_bytes()),
            _ => EventId::derived(*change.id.as_bytes(), "work-fields"),
        };
        let body = EventBody {
            event_id: id,
            event_at: Timestamp::from_millis(at),
            recorded_at: Timestamp::from_millis(recorded),
            actor: change.author.to_string(),
            context: WorkContext::default(),
            kind,
        };
        let event = match Event::from_body(body) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let current = match writes::next_state(conn, &event) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let inserted = match events::insert(conn, &event) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if !inserted {
            return Err(Domain::Collision.into());
        }
        match records::upsert(conn, &current) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        recorded = recorded.saturating_add(1);
    }
    Ok(())
}

/// Exact lifecycle mapping. Retraction is a separate event.
fn status(value: Status) -> RecordStatus {
    match value {
        Status::Open => RecordStatus::Open,
        Status::Active => RecordStatus::Active,
        Status::Blocked => RecordStatus::Blocked,
        Status::Completed => RecordStatus::Completed,
    }
}

/// Legacy tasks support purpose on creation. Objectives gain a purpose by amendment.
fn created(item: &Item, record_id: RecordId, parent_id: Option<RecordId>) -> EventKind {
    let text = item.title.to_owned();
    let tags = item.tags.to_owned();
    let status = status(item.status);
    match item.kind {
        Kind::Task => EventKind::TaskRecorded {
            record_id,
            parent_id,
            text,
            tags,
            status,
            purpose: item.purpose.to_owned(),
        },
        Kind::Objective => EventKind::ObjectiveAdded {
            record_id,
            parent_id,
            text,
            tags,
            status,
        },
    }
}

/// An edit replaces tags and explicitly distinguishes cleared optional fields from omitted fields.
fn amend(item: &Item, record_id: RecordId) -> EventKind {
    EventKind::RecordAmended {
        record_id,
        text: Some(item.title.to_owned()),
        status: Some(status(item.status)),
        purpose: item.purpose.to_owned(),
        clear_purpose: item.purpose.is_none(),
        tags: Some(item.tags.to_owned()),
        note: item.note.to_owned(),
        clear_note: item.note.is_none(),
    }
}
