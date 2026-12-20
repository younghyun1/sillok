//! Single-use recovery codes are independent of offline archive decryption kits.
use super::{
    credential::{CodeSet, Secret},
    secrets::Keys,
};
use crate::error::{Error, Result};
use data_encoding::BASE32_NOPAD;
use uuid::Uuid;
use zeroize::Zeroizing;

/// Each code carries 128 bits of OS randomness. Keep only keyed, per-owner digests in the database.
pub fn generate(keys: &Keys, handle: Uuid) -> Result<(Vec<Secret>, CodeSet)> {
    let mut codes = Vec::with_capacity(10);
    let mut digests = Vec::with_capacity(10);
    for _ in 0..10 {
        let mut bytes = Zeroizing::new([0u8; 16]);
        if getrandom::fill(bytes.as_mut()).is_err() {
            return Err(Error::Unavailable);
        }
        let code = Secret(BASE32_NOPAD.encode(bytes.as_ref()));
        digests.push(keys.digest("recovery", handle, code.0.as_bytes()));
        codes.push(code);
    }
    Ok((codes, digests))
}

/// Accept spacing or grouping without accepting other encodings of the same code.
pub fn digest(keys: &Keys, handle: Uuid, code: &Secret) -> Result<[u8; 32]> {
    if code.0.len() > 64 {
        return Err(Error::Unauthorized);
    }
    let clean = Zeroizing::new(
        code.0
            .bytes()
            .filter(|c| !c.is_ascii_whitespace() && *c != b'-')
            .map(|c| c.to_ascii_uppercase())
            .collect::<Vec<_>>(),
    );
    if clean.len() != 26
        || !clean
            .iter()
            .all(|b| b.is_ascii_uppercase() || (b'2'..=b'7').contains(b))
    {
        return Err(Error::Unauthorized);
    }
    Ok(keys.digest("recovery", handle, &clean))
}
