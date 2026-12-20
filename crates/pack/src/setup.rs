//! Provision one standalone relay. No database, administrator or network access is needed.
#![forbid(unsafe_code)]
use clap::Parser;
use sillok_pack::manual::Setup;
use std::process::ExitCode;

fn main() -> ExitCode {
    match Setup::parse().create() {
        Ok(()) => {
            println!(
                "Created private configuration. Install TLS material and initialize PostgreSQL before starting the relay."
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("Configuration failed. {error}");
            ExitCode::FAILURE
        }
    }
}
