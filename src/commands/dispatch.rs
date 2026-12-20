//! Routes a parsed command line to its handler.

use crate::cli::args::record::ObjectiveCommand;
use crate::cli::args::root::{Cli, Command};
use crate::cli::output::outcome::{Mode, Outcome};
use crate::commands::ctx::Ctx;
use crate::commands::{admin, hook, import, read, record, skill, status};
use crate::error::SillokError;
use crate::sync::service;

/// Runs one command.
pub fn execute(cli: Cli, mode: Mode) -> Result<Outcome, SillokError> {
    // The guide and installer are local to the executable. Hooks resolve their own working directory.
    let command = match cli.command {
        Command::Guide => return Ok(admin::guide()),
        Command::Skill(args) => return skill::dispatch(args.command),
        Command::Hook => return Ok(hook::run(cli.store, cli.tz)),
        other => other,
    };
    let mut ctx = match Ctx::new(cli.store, cli.tz, cli.at, cli.full) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    ctx.mode = mode;
    if let Command::Vault(args) = command {
        return super::vault::dispatch(ctx, args.command, cli.password_stdin, cli.standalone);
    }
    profile(ctx, command, cli.password_stdin, cli.standalone)
}

/// Shared by normal commands and session hooks. Choose the owner before opening any database.
pub(crate) fn profile(
    mut ctx: Ctx<'_>,
    command: Command,
    stdin: bool,
    direct: bool,
) -> Result<Outcome, SillokError> {
    if crate::vault::files::enrolled(&ctx.store_path) {
        return super::vault::existing(ctx, command, stdin, direct);
    }
    if direct || stdin {
        return Err(SillokError::operation(
            "enrollment_required",
            "Use sillok vault create or sillok vault upgrade first.",
        ));
    }
    if !crate::local::work::legacy_enabled() {
        match &command {
            Command::Status(_)
            | Command::Show(_)
            | Command::Day(_)
            | Command::Tree(_)
            | Command::Query(_) => {}
            Command::Objective(args) if matches!(args.command, ObjectiveCommand::List(_)) => {}
            Command::Doctor(args) if !args.repair && !args.prune => {}
            Command::Export(args) if args.plaintext => ctx
                .warnings
                .push("Exporting the previous Work archive in plaintext.".into()),
            Command::Export(_) => {
                return Err(SillokError::operation(
                    "plaintext_export",
                    "Confirm --plaintext before exporting the previous Work archive.",
                ));
            }
            _ => return Err(crate::local::work::enrollment_required()),
        }
    }
    route(ctx, command)
}

/// The guarded entry point above resolves enrollment once per operation.
pub(crate) fn route(mut ctx: Ctx<'_>, command: Command) -> Result<Outcome, SillokError> {
    match command {
        Command::Vault(_) => Err(crate::local::api::unexpected()),
        Command::Init => admin::init(&mut ctx),
        Command::Note(args) => record::note(&mut ctx, args),
        Command::Objective(args) => match args.command {
            ObjectiveCommand::Add(add) => record::objective_add(&mut ctx, add),
            ObjectiveCommand::Complete(complete) => record::objective_complete(&mut ctx, complete),
            ObjectiveCommand::List(list) => read::objective_list(&mut ctx, list),
        },
        Command::Amend(args) => record::amend(&mut ctx, args),
        Command::Move(args) => record::move_record(&mut ctx, args),
        Command::Retract(args) => record::retract(&mut ctx, args),
        Command::Restore(args) => record::restore(&mut ctx, &args.id),
        Command::Show(args) => read::show(&mut ctx, &args.id),
        Command::Day(args) => read::day(&mut ctx, args),
        Command::Tree(args) => read::tree(&mut ctx, args),
        Command::Query(args) => read::query(&mut ctx, args),
        Command::Status(args) => status::status(&mut ctx, args),
        Command::Export(args) => admin::export(&mut ctx, args),
        Command::Import(args) => import::import(&mut ctx, &args.path, args.dry_run),
        Command::Doctor(args) => admin::doctor(&mut ctx, args.repair, args.prune),
        Command::Sync(args) => {
            service::dispatch(&mut ctx, args.dry_run, args.background, args.command)
        }
        Command::Reset(args) => admin::reset(&mut ctx, args.yes),
        Command::Migrate(args) => import::migrate(&mut ctx, args),
        Command::Guide => Ok(admin::guide()),
        Command::Skill(args) => skill::dispatch(args.command),
        Command::Hook => Ok(Outcome::streamed("hook", serde_json::Value::Null)),
    }
}
