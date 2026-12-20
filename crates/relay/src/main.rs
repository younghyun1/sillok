//! Standalone TLS relay. Startup never creates a public account or performs an implicit migration.

use sillok_relay::service::run;
use std::process::ExitCode;

/// The serving process owns stdout. Administrative commands reserve it for protocol output.
#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mode = args.next();
    let arg = args.next();
    if mode.as_deref() == Some("--version") && arg.is_none() {
        println!("sillok-relay {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let role = match mode.as_deref() {
        Some("serve") => sillok_logging::Role::Relay,
        _ => sillok_logging::Role::Maintenance,
    };
    let _logs = sillok_logging::initialize(role);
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
            tracing::error!(
                kind = error.kind(),
                code = error.response().1,
                retryable = error.is_retryable(),
                "Relay command failed"
            );
            ExitCode::FAILURE
        }
    }
}
