//! Argon2id account verifiers. The independent local vault uses its own higher memory budget.

use super::{
    budget::Budget,
    secrets::{Keys, Name},
};
use crate::error::{Error, Result};
use argon2::{
    ARGON2ID_IDENT, Params, PasswordHash,
    password_hash::phc::{Output, ParamsString, Salt},
};
use sillok_wire::box_key::derive_material;
use unicode_normalization::{UnicodeNormalization, is_nfc};
use uuid::Uuid;
use zeroize::Zeroizing;

const MEMORY_KIB: u32 = 32 * 1024;
const PASSES: u32 = 3;
const LANES: u32 = 1;
const LENGTH: usize = 32;
const VERSION: u32 = 19;

/// Move sensitive input into a bounded blocking task. A cancelled request cannot release
/// the permit while its memory-hard function is still running.
pub async fn work<T: Send + 'static>(
    budget: &Budget,
    job: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    let permit = match budget.hashing.clone().try_acquire_owned() {
        Ok(value) => value,
        Err(_) => return Err(Error::Busy),
    };
    match tokio::task::spawn_blocking(move || {
        let result = job();
        drop(permit);
        result
    })
    .await
    {
        Ok(value) => value,
        Err(_) => Err(Error::Unavailable),
    }
}

/// Reject very large input before normalization. Do not strip spaces or change case.
pub fn normalize(input: Zeroizing<String>) -> Result<Zeroizing<String>> {
    if input.len() > 1024 || input.is_empty() {
        return Err(Error::Invalid);
    }
    let value = if is_nfc(&input) {
        input
    } else {
        Zeroizing::new(input.nfc().collect())
    };
    if value.len() > 1024 {
        return Err(Error::Invalid);
    }
    Ok(value)
}

/// Local common-password screening never transmits a candidate or hash.
fn acceptable(name: &Name, password: &str) -> bool {
    let trimmed = password.trim();
    if password.chars().count() < 15 || trimmed.is_empty() {
        return false;
    }
    let lower = Zeroizing::new(trimmed.to_lowercase());
    if lower.as_str() == name.as_ref()
        || lower.as_str() == "sillok"
        || passwords::analyzer::is_common_password(lower.as_str())
    {
        return false;
    }
    let bytes = trimmed.as_bytes();
    !(1..=bytes.len().min(12) / 2).any(|n| {
        bytes.len() >= 2 * n && bytes.iter().zip(bytes.iter().skip(n)).all(|(a, b)| a == b)
    })
}

/// Encode a standard PHC string and encrypt it before returning anything to the database.
pub fn create(keys: &Keys, owner: Uuid, name: &Name, password: &str) -> Result<Vec<u8>> {
    if !acceptable(name, password) {
        return Err(Error::Password);
    }
    seal(keys, owner, password)
}

/// Draw a fresh salt for each change, including policy upgrades.
fn seal(keys: &Keys, owner: Uuid, password: &str) -> Result<Vec<u8>> {
    let mut bytes = [0u8; 16];
    if getrandom::fill(&mut bytes).is_err() {
        return Err(Error::Unavailable);
    }
    let params = match Params::new(MEMORY_KIB, PASSES, LANES, Some(LENGTH)) {
        Ok(value) => value,
        Err(_) => return Err(Error::Config),
    };
    let fields = match ParamsString::try_from(&params) {
        Ok(value) => value,
        Err(_) => return Err(Error::Config),
    };
    let material = match derive_material(password.as_bytes(), &bytes, params) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let hash = match (Salt::new(&bytes), Output::new(material.as_ref())) {
        (Ok(salt), Ok(hash)) => PasswordHash {
            algorithm: ARGON2ID_IDENT,
            version: Some(VERSION),
            params: fields,
            salt: Some(salt),
            hash: Some(hash),
        },
        _ => return Err(Error::Config),
    };
    let phc = Zeroizing::new(hash.to_string());
    keys.wrap(owner, "argon2id", phc.as_bytes())
}

/// Never accept algorithm confusion or an unbounded work factor. Older supported
/// Argon2id settings are upgraded after both factors pass in the caller.
pub fn verify(
    keys: &Keys,
    owner: Uuid,
    password: &str,
    stored: Option<&[u8]>,
) -> Result<Option<Vec<u8>>> {
    let Some(blob) = stored else {
        // A missing or passkey-only user still pays the same KDF cost.
        let params = match Params::new(MEMORY_KIB, PASSES, LANES, Some(LENGTH)) {
            Ok(value) => value,
            Err(_) => return Err(Error::Config),
        };
        match derive_material(password.as_bytes(), &[0; 16], params) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        return Err(Error::Unauthorized);
    };
    let phc = match keys.open(owner, "argon2id", blob) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let parsed = match std::str::from_utf8(&phc) {
        Ok(text) => match PasswordHash::new(text) {
            Ok(value) if value.algorithm == ARGON2ID_IDENT && value.version == Some(VERSION) => {
                value
            }
            _ => return Err(Error::Unauthorized),
        },
        Err(_) => return Err(Error::Unauthorized),
    };
    let params = match Params::try_from(&parsed) {
        Ok(value)
            if (19 * 1024..=MEMORY_KIB).contains(&value.m_cost())
                && (2..=PASSES).contains(&value.t_cost())
                && value.p_cost() == LANES =>
        {
            value
        }
        _ => return Err(Error::Unauthorized),
    };
    let (Some(salt), Some(hash)) = (parsed.salt, parsed.hash) else {
        return Err(Error::Unauthorized);
    };
    if salt.as_ref().len() != 16 || hash.as_bytes().len() != LENGTH {
        return Err(Error::Unauthorized);
    }
    let upgrade = params.m_cost() < MEMORY_KIB || params.t_cost() < PASSES;
    let material = match derive_material(password.as_bytes(), salt.as_ref(), params) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !constant_time_eq::constant_time_eq(material.as_ref(), hash.as_bytes()) {
        return Err(Error::Unauthorized);
    }
    if upgrade {
        let encoded = match seal(keys, owner, password) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        return Ok(Some(encoded));
    }
    Ok(None)
}
