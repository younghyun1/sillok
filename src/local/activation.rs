//! Protocol activation resolves an opaque one-use token to a local session only.

use super::{
    api::{Reply, Request},
    channel::Client,
    socket,
};
use crate::{
    error::SillokError as Error,
    storage::path::remove_if_exists,
    vault::{credentials, delivery::Click, files},
};
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// No task label, executable path, argument, store path or account is admitted.
pub fn parse(uri: &str) -> Result<(Uuid, Click), Error> {
    let body = match uri.strip_prefix("sillok://reminder/") {
        Some(value) => value,
        None => return Err(invalid()),
    };
    let (raw, name) = match body.split_once('/') {
        Some(value) => value,
        None => return Err(invalid()),
    };
    let id = match Uuid::parse_str(raw) {
        Ok(value) if value.hyphenated().to_string() == raw => value,
        _ => return Err(invalid()),
    };
    let click = match name {
        "done" => Click::Done,
        "skip" => Click::Skip,
        "snooze" => Click::Snooze,
        "stop" => Click::Dismiss,
        _ => return Err(invalid()),
    };
    Ok((id, click))
}

/// Invalid input is never reflected into logs.
fn invalid() -> Error {
    Error::invalid(
        "invalid_activation",
        "Unknown or malformed reminder action.",
    )
}

/// Isolate short-lived callback routing from the database and known protocol strings.
fn marker(handle: Uuid) -> Result<PathBuf, Error> {
    let mut path = match socket::path(handle, false) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    path.set_extension("action");
    Ok(path)
}

/// Record only the profile UUID. The persistent delivery row contains the authoritative expiry.
pub fn register(handle: Uuid, store: &Path) -> Result<(), Error> {
    let path = match marker(handle) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let header = match credentials::read_header(store) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    files::write(&path, &header.profile, true)
}

/// Withdrawal invalidates any future protocol activation.
pub fn forget(handle: Uuid) -> Result<(), Error> {
    let path = match marker(handle) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    remove_if_exists(&path)
}

/// Send the action once and withdraw its routing record only on durable acknowledgement.
pub fn activate(uri: &str) -> Result<(), Error> {
    let (handle, click) = match parse(uri) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let path = match marker(handle) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let profile = match files::header(&path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let client = match Client::profile(profile) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let reply = match client.call(&Request::Click { handle, click }) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match reply {
        Reply::Changed(_) => forget(handle),
        _ => Err(invalid()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_command_or_path_injection() {
        let handle = Uuid::new_v4();
        let uri = format!("sillok://reminder/{handle}/done");
        assert!(parse(&uri).is_ok());
        for suffix in ["/../", "?store=x", " --store /tmp/empty", "#skip", "%00"] {
            assert!(parse(&format!("{uri}{suffix}")).is_err());
        }
    }
}
