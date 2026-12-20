//! Give each simulated participant independent SQLCipher, signing and recipient keys.

use jiff::Timestamp;
use sillok::vault::{migration, profile::Vault, replica::keys::Pinned};
use sillok_core::policy::Role;
use sillok_wire::{account::Session, box_key::Cost, directory::Head, local::Kit, protocol::Cursor};
use std::path::Path;
use uuid::Uuid;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const PASSWORD: &str = "a long synthetic account password";
const ORIGIN: &str = "https://relay.example";

/// The server cannot pin a profile by failing to finish the browser exchange.
pub fn profile(path: &Path, account: Option<Uuid>) -> Result<Vault> {
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match migration::enroll(path, PASSWORD, &kit, false, Cost::PORTABLE) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let mut vault = match Vault::unlock(path, PASSWORD) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match vault.signing_in("https://typo.example", true) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match vault.connected(false, Some("sign_in")) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match vault.signing_in(ORIGIN, true) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let session = Session {
        account: match account {
            Some(a) => a,
            None => vault.account(),
        },
        device: vault.device(),
        access: "a".repeat(43),
        refresh: "b".repeat(43),
        expires: Timestamp::MAX,
    };
    match vault.save_session(ORIGIN, true, &session) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    assert_eq!(vault.account(), session.account);
    assert!(vault.check_origin(ORIGIN, false).is_err());
    assert!(vault.check_origin("https://other.example", true).is_err());
    Ok(vault)
}

/// Mimic an empty authenticated service head.
pub fn publish(v: &mut Vault, id: Uuid) -> Result<Pinned> {
    let first = match v.genesis(id) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let pin = match first.pin() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match v.bind(Head {
        scope: first.roster.scope,
        cursor: Cursor {
            generation: Uuid::now_v7(),
            position: 0,
        },
        pin,
        role: Role::Owner,
        after: 0,
        since: 1,
        joined: 1,
        accepted: true,
        blocked: false,
        acknowledged: 0,
    }) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    self::pin(v, id)
}

pub fn pin(v: &Vault, id: Uuid) -> Result<Pinned> {
    let current = match v.pin(id) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match current {
        Some(pin) => Ok(pin),
        None => Err("missing pinned archive".into()),
    }
}
