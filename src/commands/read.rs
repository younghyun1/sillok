//! Read commands: show, day, tree, query, objective list.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::cli::args::read::{DayArgs, QueryArgs, TreeArgs};
use crate::cli::args::record::ObjectiveListArgs;
use crate::cli::human::records as human;
use crate::cli::output::outcome::{Mode, Outcome};
use crate::cli::output::{forest, rows, views};
use crate::commands::ctx::Ctx;
use crate::domain::record::RecordKind;
use crate::domain::text;
use crate::domain::time::Timestamp;
use crate::domain::tree::build_forest;
use crate::error::SillokError;
use crate::storage::sqlite::reads::RecordFilter;

/// `show`.
pub fn show(ctx: &mut Ctx, id: &str) -> Result<Outcome, SillokError> {
    let record_id = match ctx.record_id(id) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let human_only = ctx.mode == Mode::Human;
    let store = match ctx.open() {
        Ok(Some(value)) => value,
        Ok(None) => return Err(SillokError::RecordNotFound(id.to_string())),
        Err(error) => return Err(error),
    };
    let record = match store.record(record_id) {
        Ok(Some(value)) => value,
        Ok(None) => return Err(SillokError::RecordNotFound(id.to_string())),
        Err(error) => return Err(error),
    };
    let events = match store.record_events(record_id) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if human_only {
        drop(store);
        return Ok(Outcome::read("show", Value::Null)
            .with_human(human::show(&record, &events, &ctx.zone))
            .with_warnings(std::mem::take(&mut ctx.warnings)));
    }
    let children = match store.children(&[record_id]) {
        Ok(value) => value.into_iter().map(|child| child.id).collect::<Vec<_>>(),
        Err(error) => return Err(error),
    };
    drop(store);
    let raw: Vec<Value> = events
        .iter()
        .map(|event| match serde_json::from_str::<Value>(&event.raw) {
            Ok(value) => value,
            Err(_) => Value::String(event.raw.clone()),
        })
        .collect();
    Ok(Outcome::read(
        "show",
        views::object([
            ("record", views::record(&record, true)),
            ("children", json!(children)),
            ("events", Value::Array(raw)),
        ]),
    )
    .with_warnings(std::mem::take(&mut ctx.warnings)))
}

/// `day`.
pub fn day(ctx: &mut Ctx, args: DayArgs) -> Result<Outcome, SillokError> {
    let date = match ctx.date(args.date.as_deref()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let (start, end) = match ctx.zone.day_window(date) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let (records, activity) = match ctx.open() {
        Ok(Some(store)) => match store.day(start, end) {
            Ok(value) => value,
            Err(error) => return Err(error),
        },
        Ok(None) => (Vec::new(), HashMap::new()),
        Err(error) => return Err(error),
    };
    let nodes = match build_forest(&records, activity) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    forest::result(
        ctx.mode,
        std::mem::take(&mut ctx.warnings),
        &nodes,
        ctx.full,
        Some(forest::Day {
            date,
            tz: ctx.zone.name(),
        }),
        || human::forest(&format!("{date} ({})", ctx.zone.name()), &nodes, &ctx.zone),
    )
}

/// `tree`.
pub fn tree(ctx: &mut Ctx, args: TreeArgs) -> Result<Outcome, SillokError> {
    let raw = match (args.id, args.root, args.date) {
        (Some(id), _, _) | (None, Some(id), _) => id,
        (None, None, date) => return day(ctx, DayArgs { date }),
    };
    let record_id = match ctx.record_id(&raw) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let store = match ctx.open() {
        Ok(Some(value)) => value,
        Ok(None) => return Err(SillokError::RecordNotFound(raw)),
        Err(error) => return Err(error),
    };
    let mut records = match store.subtree(record_id) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    drop(store);
    let Some(root) = records.iter_mut().find(|row| row.id == record_id) else {
        return Err(SillokError::RecordNotFound(raw));
    };
    // The selected root omits an external parent. A parent inside this branch is a cycle.
    if let Some(parent) = root.parent.take()
        && records.iter().any(|row| row.id == parent)
    {
        return Err(SillokError::datashape(
            "invalid_datashape",
            "parent cycle in Work subtree",
        ));
    }
    let nodes = match build_forest(&records, HashMap::new()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    forest::result(
        ctx.mode,
        std::mem::take(&mut ctx.warnings),
        &nodes,
        ctx.full,
        None,
        || human::forest(&format!("Tree {record_id}"), &nodes, &ctx.zone),
    )
}

/// `query`.
pub fn query(ctx: &mut Ctx, args: QueryArgs) -> Result<Outcome, SillokError> {
    let (from, to) = match &args.date {
        Some(raw) => {
            let date = match ctx.date(Some(raw)) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            match ctx.zone.day_window(date) {
                // --to is inclusive; the window end is the next day's first instant.
                Ok((start, end)) => (
                    Some(start),
                    Some(Timestamp::from_millis(end.as_millis() - 1)),
                ),
                Err(error) => return Err(error),
            }
        }
        None => match (
            ctx.instant(args.from.as_deref()),
            ctx.instant(args.to.as_deref()),
        ) {
            (Ok(from), Ok(to)) => (from, to),
            (Err(error), _) | (_, Err(error)) => return Err(error),
        },
    };
    if let (Some(start), Some(end)) = (from, to)
        && start > end
    {
        return Err(SillokError::invalid(
            "invalid_range",
            format!("--from {start} is after --to {end}"),
        ));
    }
    let tags = match text::tags(args.tags) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let filter = RecordFilter {
        from,
        to,
        tags,
        status: args.status.map(|status| status.status()),
        kind: args.kind.map(|kind| kind.kind()),
        open_only: args.open,
        text: args.text,
        context: args.context,
        scope: None,
        limit: args.limit,
    };
    list(ctx, "query", "Query", &filter)
}

/// `objective list`.
pub fn objective_list(ctx: &mut Ctx, args: ObjectiveListArgs) -> Result<Outcome, SillokError> {
    let filter = RecordFilter {
        kind: Some(RecordKind::Objective),
        open_only: !args.all,
        limit: args.limit,
        ..RecordFilter::default()
    };
    list(ctx, "objective", "Objectives", &filter)
}

fn list(
    ctx: &mut Ctx,
    command: &'static str,
    title: &str,
    filter: &RecordFilter,
) -> Result<Outcome, SillokError> {
    let records = match ctx.open() {
        Ok(Some(store)) => match store.query(filter) {
            Ok(value) => value,
            Err(error) => return Err(error),
        },
        Ok(None) => Vec::new(),
        Err(error) => return Err(error),
    };
    rows::result(
        command,
        ctx.mode,
        std::mem::take(&mut ctx.warnings),
        &rows::Rows {
            records: rows::List(&records, ctx.full),
        },
        || human::list(title, &records, &ctx.zone),
    )
}
