//! Explicit offline checks and recovery. Never dispatch paths to a running helper.
use super::{secrets, vault};
use crate::{cli::output::outcome::Outcome, error::SillokError as Error, vault::profile::Vault};
use serde_json::json;
use sillok_wire::box_key::Cost;
use std::path::Path;

/// Retain the two-file command for local administrators. Mobile clients use the portable format.
pub(super) fn export(
    path: &Path,
    stdin: bool,
    destination: &Path,
    kit: Option<&Path>,
) -> Result<Outcome, Error> {
    let vault = match vault::open(path, stdin) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let portable = kit.is_some();
    match kit {
        Some(file) => {
            let key = match secrets::read_kit(file) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            match vault.backup_file(destination, &key) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        None => match vault.backup(destination) {
            Ok(_) => {}
            Err(error) => return Err(error),
        },
    }
    Ok(Outcome::read(
        "vault",
        json!({"portable":portable,"encrypted":true,"verified":true}),
    ))
}

/// Never depend on the state of the current profile during a drill.
pub(super) fn check(source: &Path, kit: &Path) -> Result<Outcome, Error> {
    let old = match secrets::read_kit(kit) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match Vault::check_backup(source, &old) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(Outcome::read(
        "vault",
        json!({"verified":true,"installed":false}),
    ))
}

/// The new recovery kit is durable and verified before publishing the database.
pub(super) fn restore(
    path: &Path,
    stdin: bool,
    source: &Path,
    kit: &Path,
    output: &Path,
) -> Result<Outcome, Error> {
    match crate::vault::locations::separate(path, output, "kit_path") {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match crate::vault::locations::restorable(path) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let old = match secrets::read_kit(kit) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let password = match secrets::new_password(stdin) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let cost = match Cost::DESKTOP.calibrate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let next = match secrets::create_kit(output) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let profile = match Vault::restore_file(path, source, &old, &password, &next, cost) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(Outcome::read("vault",json!({"profile":profile,"verified":true,"locked":true})).with_warnings(vec![
        "This is the same device identity. Retire the lost installation before connecting. Sign in again to sync.".into(),
        "Store the new recovery kit offline. The old one still opens the backup.".into(),
    ]))
}
