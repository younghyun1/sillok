//! Offline relay restoration never reads untrusted network locations or exposes vault keys.
use crate::{cli::output::outcome::Outcome, error::SillokError as Error, vault::files};
use sillok_wire::recovery::Challenge;
use std::path::Path;

/// Authenticate against the exclusive desktop vault rather than a live IPC session.
pub(super) fn export(
    store: &Path,
    stdin: bool,
    challenge: &Path,
    output: &Path,
) -> Result<Outcome, Error> {
    let request = match files::header::<Challenge>(challenge) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let vault = match super::vault::open(store, stdin) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mark = match vault.repair(request, output) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(Outcome::read(
        "vault",
        serde_json::json!({"archive":request.scope.archive,"generation":request.generation,"through":mark.position}),
    ))
}

/// Inspect or import an immutable legacy Git commit under the same exclusive lock.
pub(super) fn import(
    store: &Path,
    stdin: bool,
    repository: &Path,
    revision: &str,
    directory: &str,
    apply: bool,
) -> Result<Outcome, Error> {
    let mut vault = match super::vault::open(store, stdin) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let source = crate::vault::previous::Source {
        repository,
        revision,
        directory,
    };
    let result = match vault.previous(source, apply) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let report = match serde_json::to_value(result) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(Outcome::read("vault", report))
}
