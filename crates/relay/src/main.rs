//! Standalone TLS relay. Startup never creates a public account or performs an implicit migration.

use sillok_relay::service::run;
use std::process::ExitCode;

/// Structured diagnostics go to stderr. Only explicit bootstrap writes a one-time secret to stdout.
#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> ExitCode {
    if tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .json()
        .with_target(false)
        .try_init()
        .is_err()
    {
        return ExitCode::FAILURE;
    }
    let mut args = std::env::args().skip(1);
    let mode = match args.next() {
        Some(mode)
            if matches!(mode.as_str(), "serve" | "bootstrap" | "migrate")
                && args.next().is_none() =>
        {
            mode
        }
        _ => {
            tracing::error!("Use sillok-relay migrate, bootstrap or serve");
            return ExitCode::from(2);
        }
    };
    match run::command(&mode).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(error=%error,retryable=error.is_retryable(),"Relay command failed");
            ExitCode::FAILURE
        }
    }
}
