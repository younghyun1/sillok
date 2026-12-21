//! Top-level command line.

use std::path::PathBuf;

use clap::builder::{OsStringValueParser, TypedValueParser};
use clap::{Parser, Subcommand};

use crate::cli::args::admin::{DoctorArgs, ImportArgs, MigrateArgs, ResetArgs, SyncArgs};
use crate::cli::args::read::{DayArgs, ExportArgs, QueryArgs, StatusArgs, TreeArgs};
use crate::cli::args::record::{AmendArgs, IdArgs, MoveArgs, NoteArgs, ObjectiveArgs, RetractArgs};
use crate::cli::args::skill::SkillArgs;

const AFTER_HELP: &str = "Start with `sillok vault inspect`. Use `vault create` on a new path or
`vault upgrade` for an existing 1.x store. Protect the offline recovery kit.
After `sillok vault unlock`, ordinary commands use Work. `sillok vault today`
combines accessible archives. `sillok vault lock` stops reminders and sync.

Work writes print the affected ID. Reads print compact JSON. Errors go to stderr.
Use `sillok guide` for examples and `sillok vault --help` for recovery commands.";

/// Work, reminders and history across local archives.
#[derive(Debug, Parser)]
#[command(name = "sillok", version, about, after_help = AFTER_HELP)]
pub struct Cli {
    /// Store path. Defaults to SILLOK_STORE, then the platform's local data directory.
    // The stock `PathBuf` parser rejects an empty value, which would turn an
    // exported-but-empty SILLOK_STORE into a usage error; empty means unset.
    #[arg(long, global = true, env = "SILLOK_STORE", value_parser = OsStringValueParser::new().map(PathBuf::from))]
    pub store: Option<PathBuf>,

    /// Print the full JSON envelope.
    #[arg(long, global = true, conflicts_with = "human")]
    pub json: bool,

    /// Print readable text for people.
    #[arg(long, global = true)]
    pub human: bool,

    /// Include each record's work context (cwd, Git state, session).
    #[arg(long, global = true)]
    pub full: bool,

    /// When the work happened, in RFC 3339 or local YYYY-MM-DDTHH:MM with optional seconds in --tz.
    #[arg(long, global = true)]
    pub at: Option<String>,

    /// IANA timezone for day windows and naive times. Defaults to SILLOK_TZ, then the system zone.
    #[arg(long, global = true, env = "SILLOK_TZ")]
    pub tz: Option<String>,

    /// Open an encrypted profile for this command, then immediately close it.
    #[arg(long, global = true)]
    pub standalone: bool,

    /// Read password lines privately from stdin instead of the terminal.
    #[arg(long, global = true)]
    pub password_stdin: bool,

    #[command(subcommand)]
    pub command: Command,
}

/// Commands.
#[derive(Debug, Subcommand, serde::Serialize, serde::Deserialize)]
pub enum Command {
    /// Inspect, create, upgrade, unlock, back up or lock an encrypted profile.
    #[serde(skip)]
    Vault(super::vault::VaultArgs),
    /// Print the Work archive ID. Use vault create for new profiles.
    Init,
    /// Record a Work task. Defaults to completed. Prints the task ID.
    Note(NoteArgs),
    /// Add, complete, or list objectives.
    Objective(ObjectiveArgs),
    /// Change fields of a record.
    Amend(AmendArgs),
    /// Put a record under another parent, or make it top-level.
    Move(MoveArgs),
    /// Hide a record from views, keeping its history.
    Retract(RetractArgs),
    /// Undo a retraction.
    Restore(IdArgs),
    /// One record with its full event history.
    Show(IdArgs),
    /// Everything that happened on a day, as a tree.
    Day(DayArgs),
    /// A record and its visible descendants.
    Tree(TreeArgs),
    /// Search records by time, tag, status, kind, text, or context.
    Query(QueryArgs),
    /// Open objectives and recent work for the current repository.
    Status(StatusArgs),
    /// Export Work as JSON lines. Vaults require --standalone and --plaintext.
    #[serde(skip)]
    Export(ExportArgs),
    /// Merge old events in legacy mode. Use vault upgrade for a complete store.
    #[serde(skip)]
    Import(ImportArgs),
    /// Check integrity and that the projection matches a replay.
    #[serde(skip)]
    Doctor(DoctorArgs),
    /// Exchange plaintext 1.x events with a legacy Git remote in compatibility mode.
    #[serde(skip)]
    Sync(SyncArgs),
    /// Back up and empty a legacy store in compatibility mode.
    #[command(alias = "truncate")]
    #[serde(skip)]
    Reset(ResetArgs),
    /// Print the Work usage guide.
    #[serde(skip)]
    Guide,
    /// Install, inspect, or print the bundled Work instructions.
    #[serde(skip)]
    Skill(SkillArgs),
    /// Handle one integration event from stdin.
    #[serde(skip)]
    Hook,
    /// 0.10 spelling of `import`; kept so old instructions keep working.
    #[command(hide = true)]
    #[serde(skip)]
    Migrate(MigrateArgs),
}

impl Command {
    /// Stable command name used in JSON envelopes and errors.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Vault(_) => "vault",
            Self::Init => "init",
            Self::Note(_) => "note",
            Self::Objective(_) => "objective",
            Self::Amend(_) => "amend",
            Self::Move(_) => "move",
            Self::Retract(_) => "retract",
            Self::Restore(_) => "restore",
            Self::Show(_) => "show",
            Self::Day(_) => "day",
            Self::Tree(_) => "tree",
            Self::Query(_) => "query",
            Self::Status(_) => "status",
            Self::Export(_) => "export",
            Self::Import(_) => "import",
            Self::Doctor(_) => "doctor",
            Self::Sync(_) => "sync",
            Self::Reset(_) => "reset",
            Self::Guide => "guide",
            Self::Skill(_) => "skill",
            Self::Hook => "hook",
            Self::Migrate(_) => "migrate",
        }
    }
}
