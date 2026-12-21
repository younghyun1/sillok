//! Disposable fixtures for release verification and live transport measurement.
#![forbid(unsafe_code)]

#[cfg(target_os = "linux")]
mod access;
#[cfg(target_os = "linux")]
mod access_bus;
#[cfg(target_os = "linux")]
mod alarms;
mod auth;
mod browser;
#[cfg(unix)]
mod cache_drill;
mod connections;
mod disconnect;
mod exercise;
mod fixtures;
mod handoff;
mod handshake;
mod http;
mod installation;
mod local;
mod login;
mod measure;
mod metrics;
#[cfg(target_os = "linux")]
mod notification_bus;
#[cfg(all(test, unix))]
mod overlap;
mod packet;
#[cfg(target_os = "linux")]
mod participants;
mod path;
mod permissions;
mod postgres;
mod privacy;
mod process;
mod process_cli;
#[cfg(target_os = "linux")]
mod process_cold;
mod process_ui;
mod recovery;
#[cfg(unix)]
mod repositories;
mod resources;
mod retirement;
mod routine;
#[cfg(target_os = "linux")]
mod screens;
mod server;
mod snapshot;
#[cfg(unix)]
mod transfers;
#[cfg(unix)]
mod valkey;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use std::{path::PathBuf, process::ExitCode};

#[derive(Parser)]
#[command(about = "Disposable Sillok integration and performance lab")]
struct Arguments {
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Exercise the native desktop over a private Linux accessibility bus.
    #[cfg(target_os = "linux")]
    Access,
    /// Measure authorized page cache hits, invalidation and fallback against a private server.
    #[cfg(unix)]
    Repositories(repositories::Options),
    /// Compare HTTP/1.1 and HTTP/2 over reused TLS sockets with and without TCP_NODELAY.
    Http {
        #[arg(long,default_value_t=100,value_parser=clap::value_parser!(u16).range(20..=1000))]
        samples: u16,
    },
    /// Compare CLI and populated window startup on an isolated, encrypted fixture.
    Process(process::Trial),
    /// Seed a private store and emit native database timings without a service.
    Local(local::Scale),
    /// Keep a disposable synthetic profile in a fresh directory for UI verification.
    Demo(local::Demo),
    /// Two encrypted devices, a shared reminder and membership revocation.
    Exercise {
        /// Exercise the packaged Git backup utility instead of pg_basebackup.
        #[arg(long)]
        git_backup: Option<PathBuf>,
    },
    /// Hand a Playwright child one disposable HTTP-only session and synthetic signed uploads over a pipe.
    Browser {
        #[arg(long,default_value_t=16,value_parser=clap::value_parser!(u8).range(1..=100))]
        samples: u8,
    },
    /// Timed isolated SSE and HTTP/3 clients with separate process counters.
    Measure {
        #[arg(long,default_value_t=16,value_parser=clap::value_parser!(u8).range(1..=100))]
        samples: u8,
        #[arg(long,default_value_t=120,value_parser=clap::value_parser!(u16).range(0..=420))]
        idle: u16,
        #[arg(long)]
        reverse: bool,
        #[command(flatten)]
        network: path::Profile,
    },
    /// Two real Linux helper processes, private notification buses and a disposable relay.
    #[cfg(target_os = "linux")]
    Alarms(alarms::Options),
    /// Confirm live transport fallback on a loopback address with no UDP responses.
    Blocked,
    /// Rebind a live native Quinn connection, verifying delivery under the strict TLS policy.
    Handoff,
    /// Serve a temporary, loopback-only synthetic browser fixture.
    Preview {
        assets: PathBuf,
        /// Supply a synthetic Work archive and two real device invitations over private pipes.
        #[arg(long, value_parser=clap::value_parser!(u32).range(1..=20000))]
        archive_rows: Option<u32>,
        /// Explicitly allow TLS 1.3 clients without a hybrid exchange on this disposable listener.
        #[arg(long)]
        compatible: bool,
    },
    #[command(hide = true)]
    Client,
}

impl Action {
    /// Always identify the operation without printing arguments, credentials or profile paths.
    fn name(&self) -> &'static str {
        match self {
            #[cfg(target_os = "linux")]
            Self::Access => "access",
            Self::Process(_) => "process",
            Self::Local(_) => "local",
            Self::Demo(_) => "demo",
            #[cfg(unix)]
            Self::Repositories(_) => "repositories",
            Self::Http { .. } => "http",
            Self::Exercise { .. } => "exercise",
            Self::Browser { .. } => "browser",
            Self::Measure { .. } => "measure",
            Self::Preview { .. } => "preview",
            Self::Blocked => "blocked",
            Self::Handoff => "handoff",
            Self::Client => "client",
            #[cfg(target_os = "linux")]
            Self::Alarms(_) => "alarms",
        }
    }
}

/// Keep stdout restricted to fixture protocols, machine-readable results and the preview URL.
fn main() -> ExitCode {
    let _logs = sillok_logging::initialize(sillok_logging::Role::Lab);
    let command = Arguments::parse().command;
    let operation = command.name();
    let command = match command {
        Action::Process(options) => return finish(operation, process::run(options)),
        Action::Local(scale) => return finish(operation, local::measure(scale)),
        Action::Demo(options) => return finish(operation, local::demo(options)),
        other => other,
    };
    let runtime = match isolated::runtime() {
        Ok(value) => value,
        Err(error) => {
            tracing::error!(error=%error,"Cannot start lab runtime");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(execute(command));
    // After lab shutdown a cancelled stdin read can still be waiting on the test runner's pipe.
    runtime.shutdown_timeout(std::time::Duration::from_secs(3));
    finish(operation, result)
}

/// Common error reporting for local measurements and async relay probes.
fn finish(operation: &str, result: Result<()>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(operation, error = %format_args!("{error:#}"), "Lab stopped");
            ExitCode::FAILURE
        }
    }
}

/// Release all network resources before tearing down the disposable cluster, including on failure.
async fn execute(command: Action) -> Result<()> {
    #[cfg(unix)]
    if let Action::Repositories(options) = &command {
        return repositories::run(options)
            .await
            .context("measuring page repositories");
    }
    if let Action::Http { samples } = &command {
        return http::compare(*samples)
            .await
            .context("measuring warm HTTP responses");
    }
    let path = match &command {
        Action::Measure { network, .. } => Some(network),
        #[cfg(target_os = "linux")]
        Action::Alarms(options) => Some(&options.network),
        _ => None,
    };
    if let Some(network) = path
        && network.simulated()
    {
        match network.enter().await {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(error) => return Err(error),
        }
    }
    let assets = match &command {
        #[cfg(target_os = "linux")]
        Action::Access => return access::run().await.context("checking Linux accessibility"),
        Action::Handoff => return handoff::run().await,
        Action::Client => return measure::client().await,
        Action::Preview { assets, .. } => Some(assets.clone()),
        _ => None,
    };
    let mode = if matches!(
        command,
        Action::Preview {
            compatible: true,
            ..
        }
    ) {
        tracing::warn!("Lab preview allows classical TLS 1.3 on loopback");
        sillok_link::tls::Mode::Compatible
    } else {
        sillok_link::tls::Mode::Strict
    };
    #[cfg(target_os = "linux")]
    let socket = matches!(&command,Action::Alarms(options) if options.socket);
    #[cfg(not(target_os = "linux"))]
    let socket = false;
    let stop = match isolated::Stop::listen(&command) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let lab = match server::Lab::start(assets, matches!(command, Action::Blocked), mode, socket)
        .await
        .context("starting the disposable relay and PostgreSQL")
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let result = tokio::select! {
        biased;
        signal = stop.wait() => signal,
        work = run(&lab, command) => work,
    };
    // Preserve the original fault when cleanup also fails.
    match (result, lab.shutdown().await) {
        (Err(error), Err(cleanup)) => {
            tracing::warn!(error=%cleanup,"Lab cleanup also failed");
            Err(error)
        }
        (result, Ok(())) => result,
        (Ok(()), Err(error)) => Err(error.context("shutting down the disposable relay")),
    }
}

async fn run(lab: &server::Lab, command: Action) -> Result<()> {
    match command {
        Action::Browser { samples } => browser::run(lab, samples).await,
        Action::Exercise { git_backup } => exercise::run(lab, git_backup).await,
        Action::Measure {
            samples,
            idle,
            reverse,
            network,
        } => measure::run(lab, samples, idle, reverse, network).await,
        #[cfg(target_os = "linux")]
        Action::Alarms(options) => alarms::run(lab, options).await,
        #[cfg(target_os = "linux")]
        Action::Access => Err(anyhow::anyhow!("unexpected accessibility command")),
        Action::Blocked => handshake::blocked(lab).await,
        #[cfg(unix)]
        Action::Repositories(_) => Err(anyhow::anyhow!("unexpected repository command")),
        Action::Handoff => Err(anyhow::anyhow!("unexpected service command")),
        Action::Preview { archive_rows, .. } => web_archive::preview(lab, archive_rows).await,
        Action::Http { .. }
        | Action::Client
        | Action::Process(_)
        | Action::Demo(_)
        | Action::Local(_) => Err(anyhow::anyhow!("invalid lab command")),
    }
}
pub mod isolated;
pub mod legacy;
mod web_archive;
pub mod workloads;
