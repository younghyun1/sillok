//! Reproducible development bundles. No signing, installing, uploading or release builds.
mod android;
mod apple;
mod desktop;
mod host;
mod msix;
mod native;
mod pacman;
#[cfg(all(test, target_os = "linux"))]
mod pacman_tests;
mod process;
mod relay;
mod swift_tests;
mod web;

use clap::{Parser, Subcommand};
use sillok_pack::deploy;
use std::{env, io, path::Path, process::ExitCode};

#[derive(Parser)]
#[command(about)]
struct Options {
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Stage the relay with its sign-in page and optional web app.
    Relay {
        #[arg(long)]
        web: bool,
        /// Also produce an archive for installation without a container engine or Rust toolchain.
        #[arg(long)]
        manual: bool,
    },
    /// Provision a fresh directory of random role credentials and an account encryption key.
    Configure {
        #[arg(long)]
        directory: std::path::PathBuf,
        #[arg(long)]
        origin: String,
    },
    /// Create disposable socket credentials for an isolated database restore.
    ConfigureRecovery {
        #[arg(long)]
        directory: std::path::PathBuf,
    },
    /// Generate a separate encryption key for optional continuous WAL archiving.
    ConfigureWal {
        #[arg(long)]
        directory: std::path::PathBuf,
    },
    /// Add an independent cache credential to an existing private deployment.
    ConfigureValkey {
        #[arg(long)]
        directory: std::path::PathBuf,
    },
    /// Bundle the host's CLI, GUI, login item, native notifications and sync helper.
    Desktop {
        /// Include GPU and software renderers in the same binary.
        #[arg(long)]
        gpu: bool,
        /// Skip the outer archive. Useful when checking or signing staged applications.
        #[arg(long)]
        layout_only: bool,
        /// Cross-stage Windows x64 with MinGW. Uses makemsix unless --layout-only is set.
        #[arg(long, conflicts_with = "pacman")]
        windows_gnu: bool,
        /// Linux only. Create an unsigned Arch package with this positive package revision.
        #[arg(long, value_name = "REVISION", conflicts_with = "layout_only")]
        pacman: Option<std::num::NonZeroU32>,
    },
    /// Generate both sets of native bindings, without needing either target SDK.
    Bindings,
    /// Exercise Swift and the real native core on the host without requiring a simulator.
    TestSwift,
    /// Stage arm64-v8a and x86_64 JNI libraries plus Kotlin sources.
    Android,
    /// Stage Swift bindings, app icons and both Apple Silicon libraries. Requires Xcode.
    Ios,
    /// Stage the WASM module, typed bindings and two independent static web distributions.
    Web,
}

fn main() -> ExitCode {
    match execute(Options::parse().command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Packaging failed. {error}");
            ExitCode::FAILURE
        }
    }
}

/// Resolve the repository once, independent of the caller's working directory.
fn execute(command: Action) -> io::Result<()> {
    if !matches!(
        &command,
        Action::ConfigureRecovery { .. }
            | Action::ConfigureWal { .. }
            | Action::ConfigureValkey { .. }
            | Action::Configure { .. }
    ) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        match env::set_current_dir(path) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    match command {
        Action::ConfigureRecovery { directory } => deploy::recovery(&directory),
        Action::ConfigureWal { directory } => deploy::wal(&directory),
        Action::ConfigureValkey { directory } => deploy::valkey(&directory),
        Action::Configure { directory, origin } => deploy::create(&directory, &origin),
        Action::Relay { web, manual } => relay::stage(web, manual),
        Action::Desktop {
            gpu,
            layout_only,
            pacman,
            windows_gnu,
        } => desktop::stage(gpu, layout_only, pacman, windows_gnu),
        Action::Bindings => {
            match native::generate("swift") {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            match native::generate("kotlin") {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            apple::brand()
        }
        Action::TestSwift => swift_tests::run_tests(),
        Action::Android => android::stage(),
        Action::Ios => apple::stage(),
        Action::Web => web::stage(),
    }
}
