//! Explicit credential and migration commands. Secrets are never accepted on argv.

use clap::{Args, Subcommand};
use std::path::PathBuf;

#[derive(Debug, Args)]
pub struct VaultArgs {
    #[command(subcommand)]
    pub command: Operation,
}

#[derive(Debug, Subcommand)]
pub enum Operation {
    /// Read local metadata without unlocking or contacting a remote.
    Inspect,
    /// Enroll an empty store. The new kit file must be kept separately, offline.
    Create(Enrollment),
    /// Convert a reviewed legacy store, preserving a separate plaintext rollback copy.
    Upgrade(Enrollment),
    /// Preview or merge the previous Git archive from a fully fetched, trusted local commit.
    ImportGit {
        repository: PathBuf,
        #[arg(long)]
        commit: String,
        #[arg(long, default_value = "sillok")]
        directory: String,
        /// Persist after reviewing the read-only preview.
        #[arg(long)]
        apply: bool,
    },
    /// Compare an isolated server restore with local receipts and sign only the missing sealed suffix.
    RepairRelay {
        /// The scoped challenge from the offline database administrator.
        challenge: PathBuf,
        /// A new file, never a database or a plaintext export.
        #[arg(long)]
        output: PathBuf,
    },
    /// Resume an interrupted upgrade using the original enrollment password.
    Resume,
    /// Cancel a pre-switch migration and retain its encrypted copy for inspection.
    CancelUpgrade,
    /// Start a trusted per-user helper until explicit lock or sign-out.
    Unlock {
        /// Store a local credential through the operating system.
        #[arg(long, conflicts_with = "keychain")]
        remember: bool,
        /// Ask the operating system for a previously protected credential.
        #[arg(long)]
        keychain: bool,
    },
    /// Withdraw reminders, drop credentials in memory and end the session.
    Lock,
    /// Verify the store and the original Work projection.
    Doctor,
    /// Read storage, password, archive and relay policies without contacting any service.
    Security,
    /// Read recent redacted events and writer counters from the unlocked helper.
    Diagnostics {
        /// Clear helper event history and reminder issues, retaining lifetime counters.
        #[arg(long)]
        clear: bool,
    },
    /// Replace the password after authenticating the existing one.
    Passwd,
    /// Use a saved kit to set a new password and independent replacement kit.
    Recover {
        #[arg(long)]
        kit: PathBuf,
        #[arg(long)]
        kit_out: PathBuf,
    },
    /// Back up the native vault. With --kit, create a portable .sillok file.
    Backup {
        destination: PathBuf,
        /// Current offline kit. Without it, keep the original two-file database format.
        #[arg(long)]
        kit: Option<PathBuf>,
    },
    /// Verify a portable .sillok backup in an isolated directory without installing it.
    VerifyBackup {
        source: PathBuf,
        #[arg(long)]
        kit: PathBuf,
    },
    /// Restore a lost installation to a new --store path. Never run both copies.
    RestoreBackup {
        source: PathBuf,
        #[arg(long)]
        kit: PathBuf,
        #[arg(long)]
        kit_out: PathBuf,
    },
    /// Recover the original plaintext bytes to a new path before any v2 edits.
    Rollback {
        destination: PathBuf,
        #[arg(long, required = true)]
        plaintext: bool,
    },
    /// Print the active account, archives and navigation metadata.
    State,
    /// Show the combined local Today list.
    Today,
    /// Add an independent local list.
    Archive {
        name: String,
        #[arg(long)]
        shared: bool,
    },
    /// Read one typed application request from stdin and print the response.
    Request,
}

#[derive(Debug, Args)]
pub struct Enrollment {
    /// New, private recovery kit file. Never supply an existing path.
    #[arg(long)]
    pub kit_out: PathBuf,
}
