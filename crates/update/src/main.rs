//! Air-gapped signing and fail-closed staging, separate from vault and synchronization credentials.

mod offline;
mod payload;
mod state;
#[cfg(test)]
mod tests;

use clap::{Parser, Subcommand};
use jiff::Timestamp;
use semver::Version;
use sillok::{error::SillokError as Error, vault::files};
use sillok_wire::publisher::Trust;
use std::{
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(Parser)]
#[command(about = "Publish or stage a dual-signed Sillok update. No installer is executed.")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create one offline signer and its exportable verification keys.
    Generate {
        #[arg(long)]
        key: PathBuf,
        #[arg(long)]
        public: PathBuf,
    },
    /// Read an installer and sign its exact bytes. Run independently on each signing host.
    Sign {
        #[arg(long)]
        key: PathBuf,
        #[arg(long)]
        target: String,
        #[arg(long)]
        sequence: u64,
        #[arg(long)]
        version: Version,
        #[arg(long)]
        expires: Timestamp,
        #[arg(long)]
        artifact: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Display the ordered pair's fingerprint for out-of-band distribution.
    Pin {
        #[arg(long)]
        publisher: PathBuf,
        #[arg(long)]
        reviewer: PathBuf,
    },
    /// Provision trust separately from the software download. Rotation preserves the version floor.
    Trust {
        #[arg(long)]
        publisher: PathBuf,
        #[arg(long)]
        reviewer: PathBuf,
        #[arg(long)]
        pin: String,
        #[arg(long)]
        minimum: u64,
        #[arg(long)]
        replace_pin: Option<String>,
    },
    /// Verify both manifests and atomically stage a newer native package.
    Stage {
        #[arg(long)]
        publisher_manifest: PathBuf,
        #[arg(long)]
        reviewer_manifest: PathBuf,
        #[arg(long)]
        artifact: PathBuf,
    },
    /// Verify the latest staged package again before passing it to the OS.
    Ready,
    /// Print the target, trust fingerprint and minimum accepted sequence.
    Status,
}

/// Reject unreadable public files and shared signing material before provisioning.
fn keys(publisher: &Path, reviewer: &Path) -> Result<Trust, Error> {
    let publisher = match files::header(publisher) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let reviewer = match files::header(reviewer) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(Trust {
        publisher,
        reviewer,
    })
}

/// Use only the local target. An untrusted feed cannot redirect a package to another application.
fn execute(command: Command) -> Result<(), Error> {
    match command {
        Command::Generate { key, public } => offline::generate(&key, &public),
        Command::Sign {
            key,
            target,
            version,
            sequence,
            expires,
            artifact,
            out,
        } => offline::sign(&key, target, version, sequence, expires, &artifact, &out),
        Command::Pin {
            publisher,
            reviewer,
        } => {
            let trust = match keys(&publisher, &reviewer) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let pin = match trust.pin() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            println!("{pin}");
            Ok(())
        }
        command => {
            let store = match state::Store::local() {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            match command {
                Command::Trust {
                    publisher,
                    reviewer,
                    pin,
                    minimum,
                    replace_pin,
                } => {
                    let trust = match keys(&publisher, &reviewer) {
                        Ok(value) => value,
                        Err(error) => return Err(error),
                    };
                    store.trust(trust, &pin, minimum, replace_pin.as_deref())
                }
                Command::Stage {
                    publisher_manifest,
                    reviewer_manifest,
                    artifact,
                } => {
                    let release = match files::header(&publisher_manifest) {
                        Ok(value) => value,
                        Err(error) => return Err(error),
                    };
                    let review = match files::header(&reviewer_manifest) {
                        Ok(value) => value,
                        Err(error) => return Err(error),
                    };
                    let path = match store.stage(release, review, &artifact, Timestamp::now()) {
                        Ok(value) => value,
                        Err(error) => return Err(error),
                    };
                    println!("Verified package staged at {}", path.display());
                    Ok(())
                }
                Command::Ready => {
                    let path = match store.ready(Timestamp::now()) {
                        Ok(value) => value,
                        Err(error) => return Err(error),
                    };
                    println!("{}", path.display());
                    Ok(())
                }
                Command::Status => store.status(),
                _ => Err(Error::Usage("Unknown installation command.".into())),
            }
        }
    }
}

fn main() -> ExitCode {
    match execute(Cli::parse().command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Update refused. {error}");
            ExitCode::FAILURE
        }
    }
}
