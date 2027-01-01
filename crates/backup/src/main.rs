//! Scheduled server snapshots run outside the relay. The relay never gets a Git deploy key.
#![forbid(unsafe_code)]
mod binding;
mod capture;
mod chunk;
mod config;
mod database;
mod envelope;
mod error;
mod files;
mod framing;
#[cfg(test)]
mod framing_tests;
mod inventory;
mod objects;
mod options;
mod publish;
mod receipt;
mod recover;
#[cfg(test)]
mod tests;

use clap::Parser;
use error::{Error, Result};
use options::{Action, Options};
use recover::Export;
use std::{process::ExitCode, time::Duration};

/// Keep a full backup attempt shorter than the default scheduler interval.
async fn command(options: Options) -> Result<()> {
    let branch = options.branch;
    match options.action {
        Action::Init(config) => files::blocking(move || config.create(branch)).await,
        Action::Run { config, state } => publish::run(config, state, None, branch).await,
        Action::Resume {
            config,
            state,
            anchor,
        } => publish::run(config, state, Some(anchor), branch).await,
        Action::Verify(revision) => recover::recover(revision, None, branch).await,
        Action::Export {
            revision,
            identity,
            escrow_identity,
            output,
        } => {
            recover::recover(
                revision,
                Some(Export {
                    identity,
                    escrow_identity,
                    output,
                }),
                branch,
            )
            .await
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let options = Options::parse();
    let _logs = sillok_logging::initialize(sillok_logging::Role::Maintenance);
    let deadline = if matches!(options.action, Action::Run { .. }) {
        840
    } else {
        3600
    };
    let result = match tokio::time::timeout(Duration::from_secs(deadline), command(options)).await {
        Ok(value) => value,
        Err(_) => Err(Error::Timeout),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(kind=%error,retryable=error.is_retryable(),"Relay backup command failed");
            ExitCode::FAILURE
        }
    }
}
