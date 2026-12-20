//! Offline key input is restricted to an interactive terminal. Neither file is overwritten.
use jiff::Timestamp;
use semver::Version;
use sillok::{error::SillokError as Error, vault::files};
use sillok_wire::{
    box_key::Cost,
    publisher::{KeyFile, Signer},
    update::SignedRelease,
};
use std::{fs::File, path::Path};
use zeroize::Zeroizing;

/// Wipe each passphrase buffer as soon as key wrapping or unwrapping completes.
fn ask(prompt: &str) -> Result<Zeroizing<String>, Error> {
    let password = match rpassword::prompt_password(prompt) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(Zeroizing::new(password))
}

/// Generate on separate hosts. Private material never enters a profile or an installation directory.
pub fn generate(key: &Path, public: &Path) -> Result<(), Error> {
    if key == public || key.exists() || public.exists() {
        return Err(Error::Usage("Choose two unused key paths.".into()));
    }
    let password = match ask("Offline signing passphrase: ") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let confirmation = match ask("Repeat passphrase: ") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if password != confirmation {
        return Err(Error::Usage("Passphrases differ.".into()));
    }
    drop(confirmation);
    let signer = match Signer::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let cost = match Cost::DESKTOP.calibrate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let encrypted = match signer.protect(&password, cost) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    drop(password);
    let identity = match signer.public() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    drop(signer);
    match files::write(key, &encrypted, false) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    files::write(public, &identity, false)
}

/// Sign a local file without passing it through an installer, shell or archive extractor.
pub fn sign(
    key: &Path,
    target: String,
    version: Version,
    sequence: u64,
    expires: Timestamp,
    artifact: &Path,
    out: &Path,
) -> Result<(), Error> {
    let locked = match files::header::<KeyFile>(key) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let input = match File::open(artifact) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let password = match ask("Offline signing passphrase: ") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let signer = match locked.unlock(&password) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    drop(password);
    let release = match SignedRelease::sign(
        &signer,
        target,
        sequence,
        version,
        expires,
        Timestamp::now(),
        input,
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    drop(signer);
    files::write(out, &release, false)
}
