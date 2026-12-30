//! Carry the invoking checkout and read/write options across IPC without trusting process-local paths.

use super::{
    api::{Reply, Request, unexpected},
    channel,
};
use crate::{
    cli::{
        args::root::Command,
        output::outcome::{Mode, Outcome},
    },
    commands::{batch, ctx::Ctx, dispatch},
    context::capture,
    domain::{event::context::Scope, time::Timestamp},
    error::SillokError as Error,
    storage::sqlite::writes::Stamp,
    vault::profile::Vault,
};
use serde::{Deserialize, Serialize};

/// The supported input is a bounded JSON-lines batch. No file open is delegated.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub stamp: Option<Stamp>,
    pub scope: Option<Scope>,
    pub input: Option<String>,
}

/// A typed Work invocation carries no executable, environment or store path.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Invocation {
    // Invocation rejects unknown fields. Prevent older helpers silently dropping a create body or a page filter.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    extended_fields: bool,
    source: Source,
    command: Command,
    full: bool,
    #[serde(default, skip_serializing_if = "Mode::compact")]
    mode: Mode,
    at: Option<Timestamp>,
    zone: String,
    warnings: Vec<String>,
}

/// Plaintext creation is retained for explicit 1.x compatibility only.
pub fn legacy_enabled() -> bool {
    matches!(std::env::var("SILLOK_LEGACY_STORE").as_deref(), Ok("1"))
}

/// A pathname alone never authorizes a new plaintext database or unencrypted synchronization.
pub(crate) fn enrollment_required() -> Error {
    Error::operation(
        "enrollment_required",
        "Run sillok vault inspect, then vault create or vault upgrade with --kit-out before writing.",
    )
}

/// Ensure unsupported commands cannot execute on the helper, even from the same user.
fn allowed(command: &Command) -> Result<(), Error> {
    match command {
        Command::Init
        | Command::Note(_)
        | Command::Objective(_)
        | Command::Amend(_)
        | Command::Move(_)
        | Command::Retract(_)
        | Command::Restore(_)
        | Command::Show(_)
        | Command::Day(_)
        | Command::Tree(_)
        | Command::Query(_)
        | Command::Status(_) => Ok(()),
        _ => Err(Error::operation(
            "vault_command",
            "Use an explicit vault operation for encrypted backup, maintenance or sync.",
        )),
    }
}

/// Omit the marker on ordinary commands so a rolling upgrade can still serve existing clients.
fn requires_fields(command: &Command) -> bool {
    use crate::cli::args::record::ObjectiveCommand;
    match command {
        Command::Note(args) => args.body.is_some(),
        Command::Amend(args) => args.clear_body,
        Command::Objective(args) => match &args.command {
            ObjectiveCommand::Add(args) => args.body.is_some(),
            ObjectiveCommand::List(args) => args.paging.page_size.is_some(),
            ObjectiveCommand::Complete(_) => false,
        },
        Command::Day(args) => args.paging.page_size.is_some(),
        Command::Query(args) => args.paging.page_size.is_some() || args.body.is_some(),
        _ => false,
    }
}

/// Caller-local scope and identity are required even if the helper was started in another directory.
pub fn forward(mut ctx: Ctx<'_>, command: Command) -> Result<Outcome, Error> {
    match allowed(&command) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let input = if matches!(&command,Command::Note(args) if args.stdin) {
        let value = match batch::stdin() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Some(value)
    } else {
        None
    };
    let scope = if matches!(&command,Command::Status(args) if !args.all) {
        capture::current_scope()
    } else {
        None
    };
    let stamp = match &command {
        Command::Note(_)
        | Command::Objective(_)
        | Command::Amend(_)
        | Command::Move(_)
        | Command::Retract(_)
        | Command::Restore(_) => Some(ctx.stamp()),
        _ => None,
    };
    let source = Source {
        stamp,
        scope,
        input,
    };
    let request = Invocation {
        extended_fields: requires_fields(&command),
        source,
        command,
        full: ctx.full,
        mode: ctx.mode,
        at: ctx.at,
        zone: ctx.zone.name().into(),
        warnings: ctx.warnings,
    };
    let reply = match channel::submit(&ctx.store_path, Request::Work(Box::new(request))) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match reply {
        Reply::Work(outcome) => Ok(outcome),
        _ => Err(unexpected()),
    }
}

/// Use the actual profile path and owner. No forwarded option can cause an external process or alternate store.
pub(crate) fn run(vault: &mut Vault, invocation: Invocation) -> Result<Outcome, Error> {
    match allowed(&invocation.command) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let mut ctx = match Ctx::new(
        Some(vault.path().to_owned()),
        Some(invocation.zone),
        None,
        invocation.full,
    ) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    ctx.vault = Some(vault);
    ctx.source = Some(invocation.source);
    ctx.warnings = invocation.warnings;
    ctx.at = invocation.at;
    ctx.mode = invocation.mode;
    dispatch::route(ctx, invocation.command)
}

/// Only locally validated creations can fall back to write-only delivery.
pub(super) fn queue(
    path: &std::path::Path,
    invocation: Invocation,
    locked: Error,
) -> Result<Reply, Error> {
    use crate::cli::args::record::ObjectiveCommand;
    match &invocation.command {
        Command::Note(_) => {}
        Command::Objective(args) if matches!(args.command, ObjectiveCommand::Add(_)) => {}
        _ => return Err(locked),
    }
    let mut ctx = match Ctx::new(
        Some(path.to_owned()),
        Some(invocation.zone),
        None,
        invocation.full,
    ) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    ctx.queue = true;
    ctx.source = Some(invocation.source);
    ctx.warnings = invocation.warnings;
    ctx.at = invocation.at;
    ctx.mode = invocation.mode;
    match dispatch::route(ctx, invocation.command) {
        Ok(value) => Ok(Reply::Work(value)),
        Err(error) => Err(error),
    }
}
