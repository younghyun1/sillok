//! Commands that write one record: note, objective add/complete, amend,
//! move, retract, restore.

use serde_json::json;

use crate::cli::args::record::{
    AmendArgs, MoveArgs, NoteArgs, ObjectiveAddArgs, ObjectiveCompleteArgs, RetractArgs, StatusArg,
};
use crate::cli::human::records as human;
use crate::cli::output::outcome::{Mode, Outcome};
use crate::cli::output::views;
use crate::commands::ctx::Ctx;
use crate::commands::{batch, creation};
use crate::domain::event::kind::EventKind;
use crate::domain::id::RecordId;
use crate::domain::record::{Record, RecordKind, RecordStatus};
use crate::domain::text;
use crate::error::SillokError;
use crate::sync::auto;

/// `note`.
pub fn note(ctx: &mut Ctx, mut args: NoteArgs) -> Result<Outcome, SillokError> {
    let entry = match (args.stdin, args.text.take()) {
        (true, _) => return batch::notes(ctx, args),
        (false, Some(value)) => value,
        (false, None) => {
            return Err(SillokError::Usage("note needs text or --stdin".to_string()));
        }
    };
    let status = match writable_status(args.status) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let kind = match (
        text::entry(entry),
        text::optional_detail(args.purpose, "purpose"),
        text::tags(args.tags),
        ctx.optional_record_id(args.parent.as_deref()),
    ) {
        (Ok(text), Ok(purpose), Ok(tags), Ok(parent_id)) => EventKind::TaskRecorded {
            record_id: RecordId::new_v7(),
            parent_id,
            text,
            purpose,
            tags,
            status,
        },
        (Err(error), ..) | (_, Err(error), ..) | (_, _, Err(error), _) | (.., Err(error)) => {
            return Err(error);
        }
    };
    creation::one(ctx, "note", kind, args.body)
}

/// `objective add`.
pub fn objective_add(ctx: &mut Ctx, args: ObjectiveAddArgs) -> Result<Outcome, SillokError> {
    let status = match writable_status(args.status) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let kind = match (
        text::entry(args.text),
        text::tags(args.tags),
        ctx.optional_record_id(args.parent.as_deref()),
    ) {
        (Ok(text), Ok(tags), Ok(parent_id)) => EventKind::ObjectiveAdded {
            record_id: RecordId::new_v7(),
            parent_id,
            text,
            tags,
            status,
        },
        (Err(error), ..) | (_, Err(error), _) | (.., Err(error)) => return Err(error),
    };
    creation::one(ctx, "objective", kind, args.body)
}

/// `objective complete`.
pub fn objective_complete(
    ctx: &mut Ctx,
    args: ObjectiveCompleteArgs,
) -> Result<Outcome, SillokError> {
    let (record_id, note) = match (
        ctx.record_id(&args.id),
        text::optional_detail(args.note, "note"),
    ) {
        (Ok(id), Ok(note)) => (id, note),
        (Err(error), _) | (_, Err(error)) => return Err(error),
    };
    let stamp = ctx.stamp();
    let mut store = match ctx.open() {
        Ok(Some(value)) => value,
        Ok(None) => return Err(SillokError::RecordNotFound(record_id.to_string())),
        Err(error) => return Err(error),
    };
    // Kind never changes after creation, so checking before the write is race-free.
    match store.record(record_id) {
        Ok(Some(record)) if record.kind == RecordKind::Objective => {}
        Ok(Some(_)) => {
            return Err(SillokError::operation(
                "invalid_record_kind",
                format!("record `{record_id}` is a task; use `amend --status completed`"),
            ));
        }
        Ok(None) => return Err(SillokError::RecordNotFound(record_id.to_string())),
        Err(error) => return Err(error),
    }
    let record = match store.append(
        stamp,
        EventKind::RecordAmended {
            clear_note: false,
            record_id,
            text: None,
            status: Some(RecordStatus::Completed),
            purpose: None,
            clear_purpose: false,
            tags: None,
            note,
        },
    ) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    drop(store);
    // Start a due legacy sync after the completion is durable. Vault writes
    // already queued their encrypted sync intent in the same transaction.
    if ctx.vault.is_none()
        && let Some(notice) = auto::maybe_start(&ctx.store_path, ctx.now)
    {
        ctx.warnings.push(notice);
    }
    Ok(written(ctx, "objective", &record))
}

/// `amend`.
pub fn amend(ctx: &mut Ctx, args: AmendArgs) -> Result<Outcome, SillokError> {
    let record_id = match ctx.record_id(&args.id) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let status = match args.status {
        Some(value) => match writable_status(value) {
            Ok(status) => Some(status),
            Err(error) => return Err(error),
        },
        None => None,
    };
    let (text, purpose, note, tags) = match (
        optional(args.text, text::entry),
        text::optional_detail(args.purpose, "purpose"),
        text::optional_detail(args.note, "note"),
        text::tags(args.tags),
    ) {
        (Ok(text), Ok(purpose), Ok(note), Ok(tags)) => (text, purpose, note, tags),
        (Err(error), ..) | (_, Err(error), ..) | (_, _, Err(error), _) | (.., Err(error)) => {
            return Err(error);
        }
    };
    let tags = match (args.clear_tags, tags.is_empty()) {
        (true, _) => Some(Vec::new()),
        (false, true) => None,
        (false, false) => Some(tags),
    };
    if text.is_none()
        && status.is_none()
        && purpose.is_none()
        && !args.clear_purpose
        && tags.is_none()
        && note.is_none()
        && !args.clear_body
    {
        return Err(SillokError::invalid(
            "empty_amendment",
            "amend needs at least one field to change",
        ));
    }
    append(
        ctx,
        "amend",
        EventKind::RecordAmended {
            clear_note: args.clear_body,
            record_id,
            text,
            status,
            purpose,
            clear_purpose: args.clear_purpose,
            tags,
            note,
        },
    )
}

/// `move`.
pub fn move_record(ctx: &mut Ctx, args: MoveArgs) -> Result<Outcome, SillokError> {
    let (record_id, parent_id) = match (
        ctx.record_id(&args.id),
        ctx.optional_record_id(args.parent.as_deref()),
    ) {
        (Ok(id), Ok(parent)) => (id, parent),
        (Err(error), _) | (_, Err(error)) => return Err(error),
    };
    append(
        ctx,
        "move",
        EventKind::RecordMoved {
            record_id,
            parent_id,
        },
    )
}

/// `retract`.
pub fn retract(ctx: &mut Ctx, args: RetractArgs) -> Result<Outcome, SillokError> {
    let (record_id, reason) = match (ctx.record_id(&args.id), text::detail(args.reason, "reason")) {
        (Ok(id), Ok(reason)) => (id, reason),
        (Err(error), _) | (_, Err(error)) => return Err(error),
    };
    append(
        ctx,
        "retract",
        EventKind::RecordRetracted { record_id, reason },
    )
}

/// `restore`.
pub fn restore(ctx: &mut Ctx, id: &str) -> Result<Outcome, SillokError> {
    match ctx.record_id(id) {
        Ok(record_id) => append(ctx, "restore", EventKind::RecordRestored { record_id }),
        Err(error) => Err(error),
    }
}

fn append(ctx: &mut Ctx, command: &'static str, kind: EventKind) -> Result<Outcome, SillokError> {
    let stamp = ctx.stamp();
    let mut store = match ctx.open_or_create() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };

    let record = match store.append(stamp, kind) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    drop(store);
    Ok(written(ctx, command, &record))
}

pub(super) fn written(ctx: &mut Ctx, command: &'static str, record: &Record) -> Outcome {
    let data = match ctx.mode {
        Mode::Json => views::object([
            ("id", json!(record.id)),
            ("record", views::record(record, ctx.full)),
        ]),
        Mode::Compact | Mode::Human => serde_json::Value::Null,
    };
    let mut outcome = Outcome::write(command, vec![record.id.to_string()], data);
    if ctx.mode == Mode::Human {
        outcome.human = Some(human::line(record, &ctx.zone));
    }
    outcome.with_warnings(std::mem::take(&mut ctx.warnings))
}

/// Writes may not set `retracted`; that goes through `retract` so a reason is kept.
pub fn writable_status(status: StatusArg) -> Result<RecordStatus, SillokError> {
    match status {
        StatusArg::Retracted => Err(SillokError::invalid(
            "invalid_status",
            "status `retracted` is set with `sillok retract <id> --reason ...`",
        )),
        other => Ok(other.status()),
    }
}

fn optional(
    value: Option<String>,
    check: fn(String) -> Result<String, SillokError>,
) -> Result<Option<String>, SillokError> {
    match value {
        Some(raw) => match check(raw) {
            Ok(clean) => Ok(Some(clean)),
            Err(error) => Err(error),
        },
        None => Ok(None),
    }
}
