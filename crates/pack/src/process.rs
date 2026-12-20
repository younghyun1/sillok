//! Commands receive argument vectors. Stop at the first unsuccessful step.
use std::{fs, io, path::Path, process::Command};

/// Packages can run on another CPU. Drop local tuning and keep the SDK output paths stable.
pub(crate) fn cargo() -> Command {
    let mut cmd = Command::new("cargo");
    cmd.env("CARGO_ENCODED_RUSTFLAGS", "")
        .env("HOST_CFLAGS", "")
        .env("HOST_CXXFLAGS", "")
        .env("CARGO_TARGET_DIR", "target");
    cmd
}

pub(crate) fn run(command: &mut Command) -> io::Result<()> {
    let status = match command.status() {
        Ok(v) => v,
        Err(e) => {
            return Err(io::Error::other(format!(
                "{:?} could not start. {e}",
                command.get_program()
            )));
        }
    };
    if status.success() {
        return Ok(());
    }
    Err(io::Error::other(format!(
        "{:?} returned {status}",
        command.get_program()
    )))
}

pub(crate) fn copy(source: impl AsRef<Path>, target: impl AsRef<Path>) -> io::Result<()> {
    if let Some(parent) = target.as_ref().parent() {
        match fs::create_dir_all(parent) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    match fs::copy(source, target) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(())
}
