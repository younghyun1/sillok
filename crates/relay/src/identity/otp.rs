//! Authenticator apps use a fresh 256-bit seed, SHA-256, six digits and a thirty-second step.
use super::{
    credential::{Pairing, Password, Secret},
    secrets::{Keys, Name},
};
use crate::error::{Error, Result};
use jiff::Timestamp;
use qrcode::{Color, QrCode};
use totp_rs::{Algorithm, Builder, Totp};
use uuid::Uuid;
use zeroize::Zeroizing;

pub struct Setup {
    pub key: Secret,
    pub uri: Secret,
    pub pixels: Secret,
    pub width: usize,
    pub pending: Pairing,
}

/// Build the same profile for enrollment, verification and recovery.
fn build(name: &str, seed: Vec<u8>) -> Result<Totp> {
    match Builder::new()
        .with_algorithm(Algorithm::SHA256)
        .with_digits(6)
        .with_step_duration(30)
        .with_skew(1)
        .with_account_name(name)
        .with_issuer(Some("Sillok"))
        .with_secret(seed)
        .build()
    {
        Ok(value) => Ok(value),
        Err(_) => Err(Error::Invalid),
    }
}

/// Generate a binary QR matrix locally. No private URL reaches an external renderer or an image cache.
pub fn enroll(keys: &Keys, handle: Uuid, name: &Name, verifier: Vec<u8>) -> Result<Setup> {
    let mut raw = Zeroizing::new(vec![0u8; 32]);
    if getrandom::fill(&mut raw).is_err() {
        return Err(Error::Unavailable);
    }
    let seed = match keys.wrap(handle, "totp", &raw) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let otp = match build(name.as_ref(), std::mem::take(&mut raw)) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let key = Secret(otp.secret().to_base32());
    let uri = match otp.to_url() {
        Ok(value) => Secret(value),
        Err(_) => return Err(Error::Invalid),
    };
    let qr = match QrCode::new(uri.0.as_bytes()) {
        Ok(value) => value,
        Err(_) => return Err(Error::Invalid),
    };
    let width = qr.width();
    let mut pixels = String::with_capacity(width * width);
    for y in 0..width {
        for x in 0..width {
            pixels.push(if qr[(x, y)] == Color::Dark { '1' } else { '0' });
        }
    }
    Ok(Setup {
        key,
        uri,
        pixels: Secret(pixels),
        width,
        pending: Pairing { verifier, seed },
    })
}

/// Return the actual matched time step. The caller persists it with a monotonic condition.
pub fn verify(
    keys: &Keys,
    handle: Uuid,
    seed: &[u8],
    code: &Secret,
    instant: Timestamp,
) -> Result<i64> {
    if code.0.len() != 6 || !code.0.as_bytes().iter().all(u8::is_ascii_digit) {
        return Err(Error::Unauthorized);
    }
    let mut bytes = match keys.open(handle, "totp", seed) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let otp = match build("account", std::mem::take(&mut bytes)) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let now = match u64::try_from(instant.as_second()) {
        Ok(value) => value,
        Err(_) => return Err(Error::Unauthorized),
    };
    match otp.check(&code.0, now) {
        Some(step) => Ok(step as i64),
        None => Err(Error::Unauthorized),
    }
}

/// The proof of possession used at setup cannot be replayed to obtain a session.
pub fn finish(keys: &Keys, handle: Uuid, pending: Pairing, code: &Secret) -> Result<Password> {
    let step = match verify(keys, handle, &pending.seed, code, Timestamp::now()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(Password {
        verifier: pending.verifier,
        seed: pending.seed,
        step,
    })
}
