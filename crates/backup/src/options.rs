//! Provisioning reads the legacy URL only. Never inherit its branch, paths or scheduled writes.
use crate::{
    error::{Error, Result},
    files,
};
use clap::{Args, Parser, Subcommand};
use serde::{Deserialize, Serialize};
use std::{num::NonZeroU16, path::PathBuf};
use url::Url;

#[derive(Parser)]
#[command(
    about = "Encrypted PostgreSQL snapshots under encrypted/sillok-server-v1",
    version
)]
pub struct Options {
    /// Short branch name. Overrides config.json and defaults to main.
    #[arg(long, global = true, value_parser = parse_branch)]
    pub branch: Option<String>,
    #[command(subcommand)]
    pub action: Action,
}

/// Reject invalid refspecs before creating configuration or opening a repository.
fn parse_branch(value: &str) -> std::result::Result<String, String> {
    if sillok_git::process::valid_branch(value) {
        Ok(value.to_owned())
    } else {
        Err(String::from("invalid Git branch name"))
    }
}

#[derive(Subcommand)]
pub enum Action {
    /// Create new signing keys and configuration. No network access or database changes.
    Init(Box<Init>),
    /// Capture a consistent snapshot. Publish only changed state.
    Run {
        #[arg(long)]
        config: PathBuf,
        /// Owner-only durable receipts and bounded Git cache. Created on the first run.
        #[arg(long)]
        state: PathBuf,
    },
    /// Publish after host loss or key rotation. Requires fresh state and an independently verified tip.
    Resume {
        #[arg(long)]
        config: PathBuf,
        #[arg(long)]
        state: PathBuf,
        #[command(flatten)]
        anchor: Anchor,
    },
    /// Verify a specific remote revision using an independently stored trust pin.
    Verify(Revision),
    /// Authenticate and export to a fresh private directory. Never apply to a running database.
    Export {
        #[command(flatten)]
        revision: Revision,
        #[arg(long)]
        identity: PathBuf,
        #[arg(long)]
        escrow_identity: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
}

#[derive(Args)]
pub struct Init {
    #[arg(long)]
    pub config: PathBuf,
    /// One public hybrid age recipient. Never copy its secret identity to the server.
    #[arg(long)]
    pub recipient: PathBuf,
    /// Independently held recipient for account and optional push keys.
    #[arg(long)]
    pub escrow_recipient: PathBuf,
    /// A credential-free SSH URL or absolute file URL.
    #[arg(
        long,
        required_unless_present = "sync_config",
        conflicts_with = "sync_config"
    )]
    pub remote: Option<String>,
    /// Reuse a Sillok 1.x sync sidecar, mapping GitHub HTTPS to SSH.
    #[arg(long)]
    pub sync_config: Option<PathBuf>,
    #[command(flatten)]
    pub ssh: Ssh,
    #[command(flatten)]
    pub source: Source,
}

#[derive(Args, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    /// Private file containing the original relay account secret.
    #[arg(long)]
    pub account_key: PathBuf,
    #[arg(long)]
    pub push_key: Option<PathBuf>,
    /// Absolute directory containing the PostgreSQL Unix socket.
    #[arg(long, default_value = "/run/postgresql")]
    pub postgres_socket: PathBuf,
    #[arg(long, default_value = "5432")]
    pub postgres_port: NonZeroU16,
    /// Optional dedicated libpq password file. Otherwise require peer authentication.
    #[arg(long)]
    pub pgpass: Option<PathBuf>,
}

#[derive(Args, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ssh {
    /// Dedicated private deploy key. Omit both options to use the operator's SSH configuration.
    #[arg(long, requires = "known_hosts")]
    pub ssh_key: Option<PathBuf>,
    #[arg(long, requires = "ssh_key")]
    pub known_hosts: Option<PathBuf>,
}

#[derive(Args)]
pub struct Anchor {
    /// Full Git object ID from the independently retained receipt.
    #[arg(long)]
    pub commit: String,
    /// Trusted backup.pub file created by init.
    #[arg(long)]
    pub verifier: PathBuf,
}

#[derive(Args)]
pub struct Revision {
    #[arg(long)]
    pub remote: String,
    #[command(flatten)]
    pub anchor: Anchor,
    /// Search this many recent publication commits when the server refuses an older object by ID.
    #[arg(long, value_parser = clap::value_parser!(u16).range(1..=96))]
    pub history_depth: Option<u16>,
    #[command(flatten)]
    pub ssh: Ssh,
}

#[derive(Deserialize)]
struct Sidecar {
    schema_version: u32,
    url: String,
}

/// Refuse credentials, shorthand, external helper schemes and unauthenticated networking.
pub fn destination(raw: &str) -> Result<String> {
    if sillok_git::process::validate(raw).is_err() || raw.chars().any(char::is_control) {
        return Err(Error::Destination);
    }
    let url = match Url::parse(raw) {
        Ok(value) => value,
        Err(_) => return Err(Error::Destination),
    };
    match url.scheme() {
        "https" if url.host_str() == Some("github.com") && url.port().is_none() => {
            Ok(format!("ssh://git@github.com{}", url.path()))
        }
        "ssh" | "file" if url.as_str() == raw => Ok(raw.to_owned()),
        _ => Err(Error::Destination),
    }
}

impl Init {
    /// Extract the configured destination without contacting it.
    pub fn destination(&self) -> Result<String> {
        match (&self.remote, &self.sync_config) {
            (Some(raw), None) => destination(raw),
            (None, Some(path)) => {
                let sidecar: Sidecar = match files::json(path, false) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                if sidecar.schema_version != 2 {
                    return Err(Error::Destination);
                }
                destination(&sidecar.url)
            }
            _ => Err(Error::Destination),
        }
    }
}
