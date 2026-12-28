//! Launch the installed sibling helper. Secrets cross only the inherited anonymous stdin pipe.

use super::{
    api::{Reply, unexpected},
    frame,
};
use crate::error::SillokError as Error;
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    process::{Command, Stdio},
};
use zeroize::Zeroize;

/// Locked helpers never listen for passwords over a public or local server endpoint.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Start {
    pub password: String,
    pub use_keychain: bool,
    pub remember: bool,
    /// A desktop session may reopen its window once when the helper expires.
    #[serde(default)]
    pub desktop: bool,
}

impl Drop for Start {
    fn drop(&mut self) {
        self.password.zeroize();
    }
}

/// Find only a sibling of the running, installed application. Never resolve a password recipient via PATH.
pub fn launch(store: &Path, secret: &Start) -> Result<(), Error> {
    let current = match std::env::current_exe() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let executable =
        current.with_file_name(format!("sillok-helper{}", std::env::consts::EXE_SUFFIX));
    let mut command = Command::new(executable);
    command
        .arg("--store")
        .arg(store)
        .arg("--inherited")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = match command.spawn() {
        Ok(value) => value,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(Error::operation(
                "helper_missing",
                "Install sillok-helper beside the application or use --standalone.",
            ));
        }
        Err(error) => return Err(error.into()),
    };
    let mut pipe = match child.stdin.take() {
        Some(value) => value,
        None => return Err(unexpected()),
    };
    match frame::send(&mut pipe, secret, 8192) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    drop(pipe);
    let mut ready = match child.stdout.take() {
        Some(value) => value,
        None => return Err(unexpected()),
    };
    let status: Reply = match frame::read(&mut ready, 65536) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    drop(ready);
    // A GUI can outlive several helper sessions. Reap each child after it exits.
    let reaper = std::thread::Builder::new()
        .name("helper-exit".into())
        .spawn(move || {
            if let Err(error) = child.wait() {
                tracing::warn!(kind=?error.kind(),"Cannot observe helper exit");
            }
        });
    if let Err(error) = reaper {
        tracing::warn!(kind=?error.kind(),"Cannot track helper exit");
    }
    let status = match status.checked() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match status {
        Reply::Ok => Ok(()),
        _ => Err(unexpected()),
    }
}
