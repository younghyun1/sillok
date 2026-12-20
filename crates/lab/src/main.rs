//! Disposable fixtures for release verification and live transport measurement.
#![forbid(unsafe_code)]

#[cfg(target_os = "linux")]
mod alarms;
mod auth;
mod browser;
mod connections;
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
mod packet;
#[cfg(target_os = "linux")]
mod participants;
mod path;
mod permissions;
mod postgres;
mod privacy;
mod process;
mod process_cli;
mod process_ui;
mod recovery;
mod resources;
mod retirement;
mod routine;
mod server;

use clap::{Parser, Subcommand};
use std::{path::PathBuf, process::ExitCode};

type Failure = Box<dyn std::error::Error + Send + Sync>;
type Result<T> = std::result::Result<T, Failure>;

#[derive(Parser)]
#[command(about = "Disposable Sillok integration and performance lab")]
struct Arguments {
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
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
    Demo { parent: PathBuf },
    /// Two encrypted devices, a shared reminder and membership revocation.
    Exercise,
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
    Alarms {
        #[arg(long,default_value_t=20,value_parser=clap::value_parser!(u8).range(1..=100))]
        samples: u8,
        #[arg(long)]
        quic: bool,
        #[command(flatten)]
        network: path::Profile,
    },
    /// Confirm live transport fallback on a loopback address with no UDP responses.
    Blocked,
    /// Rebind a live native Quinn connection, verifying delivery under the strict TLS policy.
    Handoff,
    /// Serve a temporary, loopback-only synthetic browser fixture.
    Preview {
        assets: PathBuf,
        /// Explicitly allow TLS 1.3 clients without a hybrid exchange on this disposable listener.
        #[arg(long)]
        compatible: bool,
    },
    #[command(hide = true)]
    Client,
}

fn main() -> ExitCode {
    if tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_max_level(tracing::Level::WARN)
        .try_init()
        .is_err()
    {
        return ExitCode::FAILURE;
    }
    let command = match Arguments::parse().command {
        Action::Process(options) => return finish(process::run(options)),
        Action::Local(scale) => return finish(local::measure(scale)),
        Action::Demo { parent } => return finish(local::demo(&parent)),
        other => other,
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .worker_threads(2)
        .on_thread_unpark(resources::unpark)
        .build()
    {
        Ok(value) => value,
        Err(error) => {
            tracing::error!(error=%error,"Cannot start lab runtime");
            return ExitCode::FAILURE;
        }
    };
    finish(runtime.block_on(execute(command)))
}

/// Common error reporting for local measurements and async relay probes.
fn finish(result: Result<()>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(error=%error,"Lab stopped");
            ExitCode::FAILURE
        }
    }
}

/// Release all network resources before tearing down the disposable cluster, including on failure.
async fn execute(command: Action) -> Result<()> {
    if let Action::Http { samples } = &command {
        return http::compare(*samples).await;
    }
    let path = match &command {
        Action::Measure { network, .. } => Some(network),
        #[cfg(target_os = "linux")]
        Action::Alarms { network, .. } => Some(network),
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
    let lab = match server::Lab::start(assets, matches!(command, Action::Blocked), mode).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let result = tokio::select! {
        work=run(&lab,command)=>work,
        signal=tokio::signal::ctrl_c()=>match signal{Ok(())=>Ok(()),Err(error)=>Err(error.into())},
    };
    match lab.shutdown().await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    result
}

async fn run(lab: &server::Lab, command: Action) -> Result<()> {
    match command {
        Action::Browser { samples } => browser::run(lab, samples).await,
        Action::Exercise => exercise::run(lab).await,
        Action::Measure {
            samples,
            idle,
            reverse,
            network,
        } => measure::run(lab, samples, idle, reverse, network).await,
        #[cfg(target_os = "linux")]
        Action::Alarms {
            samples,
            quic,
            network,
        } => alarms::run(lab, samples, quic, network).await,
        Action::Blocked => handshake::blocked(lab).await,
        Action::Handoff => Err("unexpected service command".into()),
        Action::Preview { .. } => {
            let token = match lab.bootstrap().await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            println!(
                "{}\nDisposable enrollment code {token}",
                lab.relay.origin.as_str()
            );
            std::future::pending().await
        }
        Action::Http { .. }
        | Action::Client
        | Action::Process(_)
        | Action::Demo { .. }
        | Action::Local(_) => Err("invalid lab command".into()),
    }
}
pub mod isolated;
pub mod legacy;
pub mod workloads;
