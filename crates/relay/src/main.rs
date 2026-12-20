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
    let mode = args.next();
    let arg = args.next();
    let result = match (mode.as_deref(), arg.as_deref(), args.next()) {
        (Some(name @ ("serve" | "bootstrap" | "migrate")), None, None) => run::command(name).await,
        (Some(name @ ("restore-fence" | "restore-list")), None, None)
        | (Some(name @ ("restore-challenge" | "restore-apply")), Some(_), None) => {
            sillok_relay::service::recovery::run(name, arg).await
        }
        _ => {
            tracing::error!(
                "Use migrate, bootstrap, serve, restore-fence, restore-list, restore-challenge STREAM or restore-apply FILE"
            );
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(error=%error,retryable=error.is_retryable(),"Relay command failed");
            ExitCode::FAILURE
        }
    }
}
