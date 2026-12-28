//! Explicit OS-assisted unlock. Never recover by substituting an empty password or a file-based key.

use sillok::{
    error::SillokError as Error,
    local::startup::Start,
    vault::{credentials::read_header, profile::Vault},
};
use sillok_wire::box_key::Key;
use std::path::Path;
use zeroize::Zeroizing;

/// Authorization occurs in the operating system. Treat locked or unavailable providers identically.
fn unavailable() -> Error {
    Error::operation(
        "credential_unavailable",
        "The operating system could not authorize the stored device credential. Unlock manually.",
    )
}

/// Use profile UUIDs, without usernames, titles or directory names.
fn entry(profile: uuid::Uuid) -> Result<keyring::Entry, Error> {
    match keyring::Entry::new("dev.cyh.sillok.device.v1", &profile.to_string()) {
        Ok(value) => Ok(value),
        Err(_) => Err(unavailable()),
    }
}

/// On normal sign-in no credential API is initialized. Keychain storage is explicit.
pub fn open(path: &Path, start: &Start) -> Result<Vault, Error> {
    if start.use_keychain {
        if !start.password.is_empty() || start.remember {
            return Err(Error::Usage(
                "Use the saved unlock or enter a password separately.".into(),
            ));
        }
        // An absent, expired or pre-upgrade grant never reaches the credential provider.
        if !sillok::vault::session::resumable(path) {
            return Err(Error::operation(
                "vault_locked",
                "No current saved unlock. Enter your local vault password to start a 24-hour session.",
            ));
        }
        let header = match read_header(path) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let item = match entry(header.profile) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let secret = match item.get_secret() {
            Ok(value) => Zeroizing::new(value),
            Err(_) => return Err(unavailable()),
        };
        let key = match Key::read(&secret) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        drop(secret);
        return Vault::trusted(path, &key);
    }
    let vault = match Vault::unlock(path, &start.password) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    // A password-only session must supersede any previous automatic unlock.
    if let Err(error) = vault.revoke() {
        return Err(error);
    }
    if start.remember {
        let item = match entry(vault.profile()) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let key = match Key::random() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if item.set_secret(key.expose()).is_err() {
            return Err(Error::operation(
                "credential_save_failed",
                "Could not save access in the OS credential store. Unlock the store or turn off the 24-hour option and try again.",
            ));
        }
        match vault.remember(&key) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(vault)
}
/// Disable future keychain use without replacing the password.
pub fn forget(vault: &Vault) -> Result<(), Error> {
    let item = match entry(vault.profile()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match item.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => {}
        Err(_) => return Err(unavailable()),
    }
    sillok::storage::path::remove_if_exists(&sillok::storage::path::with_suffix(
        vault.path(),
        ".trusted",
    ))
}
