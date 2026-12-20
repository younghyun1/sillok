//! Offline staging checks use fresh in-memory publisher keys and a disposable directory.

use crate::state::Store;
use jiff::Timestamp;
use semver::Version;
use sillok::error::SillokError as Error;
use sillok_wire::{
    publisher::{Signer, Trust},
    update::SignedRelease,
};
use std::{env, fs};

fn authorities(primary: &Signer, reviewer: &Signer) -> Result<Trust, Error> {
    let publisher = match primary.public() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let reviewer = match reviewer.public() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(Trust {
        publisher,
        reviewer,
    })
}

#[test]
fn failed_updates_do_not_advance_the_floor_or_remove_a_working_copy() -> Result<(), Error> {
    let dir = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let root = dir.path().join("state");
    let store = match Store::open(root.clone()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(Store::open(root.clone()).is_err());
    let first = match Signer::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let second = match Signer::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let trust = match authorities(&first, &second) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let pin = match trust.pin() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match store.trust(trust, &pin, 10, None) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let target = format!("desktop-{}-{}", env::consts::OS, env::consts::ARCH);
    let now = Timestamp::UNIX_EPOCH;
    let expires = match Timestamp::from_second(900) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let bytes = b"synthetic package";
    let sign = |seed: &Signer, sequence, patch| {
        SignedRelease::sign(
            seed,
            target.clone(),
            sequence,
            Version::new(42, 0, patch),
            expires,
            now,
            &bytes[..],
        )
    };
    let input = dir.path().join("package");
    match fs::write(&input, bytes) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let stage = |sequence, patch| -> Result<_, Error> {
        let release = match sign(&first, sequence, patch) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let review = match sign(&second, sequence, patch) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        store.stage(release, review, &input, now)
    };
    assert!(stage(10, 1).is_err());
    let ready = match stage(11, 1) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(stage(11, 2).is_err());
    assert!(stage(12, 0).is_err());
    match fs::write(&input, b"synthetic PACKage") {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    assert!(stage(12, 2).is_err());
    let checked = match store.ready(now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(checked, ready);
    assert!(store.ready(expires).is_err());
    match fs::write(&input, bytes) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let replacement = match stage(12, 2) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(!ready.exists());
    match fs::write(replacement, b"corrupt") {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    drop(store);
    let again = match Store::open(root) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(again.ready(now).is_err());
    let rotated = match authorities(&second, &first) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let next_pin = match rotated.pin() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(again.trust(rotated, &next_pin, 9, Some(&pin)).is_err());
    let rotated = match authorities(&second, &first) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    again.trust(rotated, &next_pin, 12, Some(&pin))
}
