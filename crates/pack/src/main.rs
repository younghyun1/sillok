//! Reproducible development bundles. No signing, installing, uploading or release builds.
mod android;
mod apple;
mod native;
mod process;
mod web;

use clap::{Parser, Subcommand};
use std::{env, io, path::Path, process::ExitCode};

#[derive(Parser)]
#[command(about)]
struct Options {
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Generate both sets of native bindings, without needing either target SDK.
    Bindings,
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
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    match env::set_current_dir(path) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match command {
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
        Action::Android => android::stage(),
        Action::Ios => apple::stage(),
        Action::Web => web::stage(),
    }
}
