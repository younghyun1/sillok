//! Disposable fixtures for release verification and live transport measurement.
#![forbid(unsafe_code)]

mod auth;
mod exercise;
mod installation;
mod issuer;
mod measure;
mod metrics;
mod packet;
mod permissions;
mod postgres;
mod recovery;
mod resources;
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
    /// Two encrypted devices, a shared reminder and membership revocation.
    Exercise,
    /// Timed isolated SSE and HTTP/3 clients with separate process counters.
    Measure {
        #[arg(long,default_value_t=16,value_parser=clap::value_parser!(u8).range(1..=20))]
        samples: u8,
        #[arg(long,default_value_t=120,value_parser=clap::value_parser!(u16).range(0..=420))]
        idle: u16,
        #[arg(long)]
        reverse: bool,
    },
    /// Serve a temporary, loopback-only synthetic browser fixture.
    Preview { assets: PathBuf },
    #[command(hide = true)]
    Client,
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> ExitCode {
    if tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_max_level(tracing::Level::WARN)
        .try_init()
        .is_err()
    {
        return ExitCode::FAILURE;
    }
    match execute(Arguments::parse().command).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(error=%error,"Lab stopped");
            ExitCode::FAILURE
        }
    }
}

/// Release all network resources before tearing down the disposable cluster, including on failure.
async fn execute(command: Action) -> Result<()> {
    let assets = match &command {
        Action::Client => return measure::client().await,
        Action::Preview { assets } => Some(assets.clone()),
        _ => None,
    };
    let lab = match server::Lab::start(assets).await {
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
        Action::Exercise => exercise::run(lab).await,
        Action::Measure {
            samples,
            idle,
            reverse,
        } => measure::run(lab, samples, idle, reverse).await,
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
        Action::Client => Err("invalid lab command".into()),
    }
}
pub mod isolated;
