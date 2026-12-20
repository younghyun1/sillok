//! Convert private GUI edits into the original Work vocabulary, preserving CLI history and day views.

use super::{items, work, work_fields, work_replay};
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
};
use rusqlite::{Connection, OptionalExtension};
use sillok_core::{
    Error as Domain,
    client::Ref,
    schedule::clock::millis,
    task::{Change, Event as ChangeEvent, Item, Kind, Status, WorkStamp, valid},
};
use uuid::Uuid;

/// Record the local observation once, under the same transaction as
/// validation. Replicas never infer a move from their own current parent.
pub(super) fn stamp(conn: &Connection, change: &mut ChangeEvent) -> Result<(), Error> {
    let (id, parent) = match &change.change {
        Change::Save { item, base } => (item.id, base.map(|_| item.parent)),
        Change::Trash { item, .. } | Change::Restore { item, .. } => (*item, None),
        _ => return Ok(()),
    };
    let at = change.recorded;
    let previous = match conn
        .query_row(
            "SELECT record_parent_record_id,(SELECT event_recorded_at_ms FROM event
        WHERE event_record_id=?1 ORDER BY event_recorded_at_ms DESC,event_id DESC LIMIT 1)
        FROM record WHERE record_id=?1",
            [id],
            |r| <(Option<Uuid>, i64)>::try_from(r),
        )
        .optional()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let moved = match previous {
        Some((current, latest)) => {
            if latest >= millis(at) {
                let next = match jiff::Timestamp::from_millisecond(latest.saturating_add(1)) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                change.recorded = next;
            }
            parent.is_some_and(|value| value != current)
        }
        None => false,
    };
    change.work = Some(WorkStamp { at, moved });
    Ok(())
}

/// Save the writer's canonical operations even when another device has
/// independently edited the same item. The CLI and GUI share one replay.
pub(crate) fn mirror(conn: &Connection, change: &ChangeEvent, local: bool) -> Result<(), Error> {
    let Some(item) = change.change.item() else {
        return Err(Domain::Reference.into());
    };
    let key = Ref {
        archive: change.archive,
        item,
    };
    let record_id = RecordId::from_bytes(*item.as_bytes());
    let stamp = match change.work {
        Some(value) => value,
        None => WorkStamp {
            at: change.recorded,
            moved: false,
        },
    };
    if stamp.at > change.recorded
        || (stamp.moved && !matches!(change.change, Change::Save { base: Some(_), .. }))
    {
        return Err(Domain::Invalid("Work timestamp or move").into());
    }
    if local {
        match items::apply(conn, change, true) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    } else {
        match work_fields::conflict(conn, key, change) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let mut extra = None;
    let primary = match &change.change {
        Change::Save { item, base } => {
            if !local {
                match item.validate() {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
            }
            let parent = item.parent.map(|id| RecordId::from_bytes(*id.as_bytes()));
            if base.is_none() {
                if item.note.is_some() || (item.kind == Kind::Objective && item.purpose.is_some()) {
                    extra = Some(amend(item, record_id));
                }
                created(item, record_id, parent)
            } else {
                if stamp.moved {
                    extra = Some(EventKind::RecordMoved {
                        record_id,
                        parent_id: parent,
                    });
                }
                amend(item, record_id)
            }
        }
        Change::Trash { reason, .. } if valid(reason, 2048) => EventKind::RecordRetracted {
            record_id,
            reason: reason.to_owned(),
        },
        Change::Restore { .. } => EventKind::RecordRestored { record_id },
        _ => return Err(Domain::Invalid("Work change").into()),
    };
    for (offset, kind) in std::iter::once(primary).chain(extra).enumerate() {
        let event_id = match offset {
            0 => EventId::from_bytes(*change.id.as_bytes()),
            _ => EventId::derived(*change.id.as_bytes(), "work-fields"),
        };
        let event = match Event::from_body(EventBody {
            event_id,
            event_at: Timestamp::from_millis(millis(stamp.at)),
            recorded_at: Timestamp::from_millis(millis(change.recorded)),
            actor: change.author.to_string(),
            context: WorkContext::default(),
            kind,
        }) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match work_replay::insert(conn, &event, key.archive) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    match work::index(conn, key) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    if !local && let Change::Save { item, .. } = &change.change {
        match work_fields::decorate(conn, key, Some((change.id, item))) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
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
