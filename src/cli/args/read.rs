//! Arguments of the read commands.

use clap::{Args, Subcommand};

use crate::cli::args::record::{KindArg, StatusArg};

/// Opt in to bounded pages. Existing reads retain their original response shape.
#[derive(Default, serde::Serialize, serde::Deserialize, Debug, Args)]
pub struct PageArgs {
    /// Fetch 1 to 128 matches per page. Day pages also show their ancestors.
    #[arg(long, value_parser=clap::value_parser!(u16).range(1..=128))]
    pub page_size: Option<u16>,
    /// Resume with the previous page's next_cursor and the same filters.
    #[arg(long, requires = "page_size")]
    pub cursor: Option<String>,
}

/// `day`.
#[derive(serde::Serialize, serde::Deserialize, Debug, Args)]
pub struct DayArgs {
    #[command(flatten)]
    #[serde(default)]
    pub paging: PageArgs,
    /// YYYY-MM-DD in --tz; defaults to today.
    #[arg(long)]
    pub date: Option<String>,
}

/// `tree`.
#[derive(serde::Serialize, serde::Deserialize, Debug, Args)]
pub struct TreeArgs {
    /// Root record id.
    pub id: Option<String>,
    /// 0.10 spelling of the root id.
    #[arg(long, hide = true)]
    pub root: Option<String>,
    /// 0.10 day tree; now the same as `day --date`.
    #[arg(long, hide = true)]
    pub date: Option<String>,
}

/// `query`.
#[derive(serde::Serialize, serde::Deserialize, Debug, Args)]
pub struct QueryArgs {
    #[command(flatten)]
    #[serde(default)]
    pub paging: PageArgs,
    /// Created at or after (RFC 3339 or naive in --tz).
    #[arg(long, alias = "since", conflicts_with = "date")]
    pub from: Option<String>,
    /// Created at or before; defaults to now.
    #[arg(long, conflicts_with = "date")]
    pub to: Option<String>,
    /// Created on this local date.
    #[arg(long)]
    pub date: Option<String>,
    /// Required tag; repeat or comma-separate for several.
    #[arg(long = "tag", value_delimiter = ',')]
    pub tags: Vec<String>,
    #[arg(long, value_enum)]
    pub status: Option<StatusArg>,
    #[arg(long, value_enum)]
    pub kind: Option<KindArg>,
    /// Only open, active, or blocked records.
    #[arg(long)]
    pub open: bool,
    /// Case-insensitive text substring.
    #[arg(long)]
    pub text: Option<String>,
    /// Case-insensitive substring of the multiline body.
    #[arg(long)]
    pub body: Option<String>,
    /// Substring of the repository root or working directory.
    #[arg(long)]
    pub context: Option<String>,
    /// Keep the newest N matches.
    #[arg(long, default_value_t = 100, conflicts_with = "page_size")]
    pub limit: usize,
}

/// `status`.
#[derive(serde::Serialize, serde::Deserialize, Debug, Args)]
pub struct StatusArgs {
    /// Every repository, not just the current one.
    #[arg(long)]
    pub all: bool,
    /// Recent records to show.
    #[arg(long, default_value_t = 10)]
    pub limit: usize,
}

/// `export`.
#[derive(serde::Serialize, serde::Deserialize, Debug, Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct ExportArgs {
    /// Acknowledge plaintext output. An encrypted vault also requires --standalone.
    #[arg(long)]
    pub plaintext: bool,
    /// Raw events (the portable archive) instead of records.
    #[arg(long)]
    pub events: bool,
    #[arg(long)]
    pub from: Option<String>,
    #[arg(long)]
    pub to: Option<String>,
    #[command(subcommand)]
    pub format: Option<ExportFormat>,
}

/// 0.10 `export json`; kept as an alias of `export`.
#[derive(serde::Serialize, serde::Deserialize, Debug, Subcommand)]
pub enum ExportFormat {
    #[command(hide = true)]
    Json(ExportRange),
}

/// Range arguments of the 0.10 alias.
#[derive(serde::Serialize, serde::Deserialize, Debug, Args)]
pub struct ExportRange {
    #[arg(long)]
    pub from: Option<String>,
    #[arg(long)]
    pub to: Option<String>,
}
