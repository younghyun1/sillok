//! Independent random keys, bounded authenticated objects and password wrapping.

use crate::{Error, OBJECT_LIMIT, Result};
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305,
    aead::{Aead, Payload},
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// Non-copyable key material. No Debug, Display or serialization.
pub struct Key(Zeroizing<[u8; 32]>);

/// The random extended nonce is saved with the one ciphertext used for all retries.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Ciphertext {
    pub nonce: [u8; 24],
    #[serde(with = "bytes")]
    pub data: Vec<u8>,
}

impl Key {
    /// Generate an independent data key directly from the system source.
    pub fn random() -> Result<Self> {
        let mut secret = Zeroizing::new([0; 32]);
        match getrandom::fill(secret.as_mut()) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(Self(secret))
    }

    /// Copy only at a secret store boundary that reuses its input buffer.
    pub fn read(bytes: &[u8]) -> Result<Self> {
        match <&[u8; 32]>::try_from(bytes) {
            Ok(secret) => Ok(Self(Zeroizing::new(*secret))),
            Err(_) => Err(Error::Invalid),
        }
    }

    /// A short-lived borrow for the native driver or the credential manager.
    pub fn expose(&self) -> &[u8; 32] {
        &self.0
    }

    /// Encrypt one object. Context comes from the authenticated protocol, never from the plaintext.
    pub fn seal(&self, context: &[u8], message: &[u8]) -> Result<Ciphertext> {
        if message.len() > OBJECT_LIMIT {
            return Err(Error::Limit);
        }
        let mut nonce = [0; 24];
        match getrandom::fill(&mut nonce) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let cipher = XChaCha20Poly1305::new(self.expose().into());
        match cipher.encrypt(
            (&nonce).into(),
            Payload {
                msg: message,
                aad: context,
            },
        ) {
            Ok(data) => Ok(Ciphertext { nonce, data }),
            Err(_) => Err(Error::Authentication),
        }
    }

    /// Authenticate the context before returning any decrypted bytes.
    pub fn open(&self, context: &[u8], sealed: &Ciphertext) -> Result<Zeroizing<Vec<u8>>> {
        if sealed.data.len() > OBJECT_LIMIT + 16 {
            return Err(Error::Limit);
        }
        let cipher = XChaCha20Poly1305::new(self.expose().into());
        match cipher.decrypt(
            (&sealed.nonce).into(),
            Payload {
                msg: &sealed.data,
                aad: context,
            },
        ) {
            Ok(data) => Ok(Zeroizing::new(data)),
            Err(_) => Err(Error::Authentication),
        }
    }

    /// Only allow calibrated and bounded parameter sets. A header cannot request arbitrary memory.
    pub fn derive(password: &[u8], salt: &[u8; 16], cost: Cost) -> Result<Self> {
        match cost.validate() {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if password.len() > 1024 || password.is_empty() {
            return Err(Error::Credentials);
        }
        let params = match Params::new(cost.kib, cost.passes, 1, Some(32)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let key = match derive_material(password, salt, params) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self(key))
    }
}

/// The allocator used by Argon2 does not clear its scratch space on drop.
/// Own the blocks explicitly so both success and error paths erase them.
pub fn derive_material(
    password: &[u8],
    salt: &[u8],
    params: Params,
) -> Result<Zeroizing<[u8; 32]>> {
    if !(19 * 1024..=524288).contains(&params.m_cost())
        || !(2..=6).contains(&params.t_cost())
        || params.p_cost() != 1
        || password.len() > 1024
    {
        return Err(Error::Credentials);
    }
    let count = params.block_count();
    let mut blocks = Zeroizing::new(Vec::<argon2::Block>::new());
    if blocks.try_reserve_exact(count).is_err() {
        return Err(Error::Limit);
    }
    blocks.resize(count, argon2::Block::default());
    let kdf = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = Zeroizing::new([0; 32]);
    match kdf.hash_password_into_with_memory(password, salt, key.as_mut(), blocks.as_mut_slice()) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(key)
}

/// Binary strings have a single base64 spelling. Decoding is bounded before allocation.
pub mod bytes {
    use data_encoding::BASE64URL_NOPAD;
    use serde::{
        Deserializer, Serializer,
        de::{Error, Visitor},
    };
    use std::fmt;

    /// Stream canonical base64 to JSON writers. A binary transfer carries the original bytes.
    pub fn serialize<S: Serializer>(data: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        if serializer.is_human_readable() {
            serializer.collect_str(&BASE64URL_NOPAD.encode_display(data))
        } else {
            serializer.serialize_bytes(data)
        }
    }

    /// Borrow the input directly. Neither representation needs an intermediate string.
    pub fn deserialize<'de, D: Deserializer<'de>>(reader: D) -> Result<Vec<u8>, D::Error> {
        if reader.is_human_readable() {
            reader.deserialize_str(Octets)
        } else {
            reader.deserialize_bytes(Octets)
        }
    }

    struct Octets;

    impl Visitor<'_> for Octets {
        type Value = Vec<u8>;

        fn expecting(&self, out: &mut fmt::Formatter) -> fmt::Result {
            out.write_str("bounded binary data")
        }

        fn visit_str<E: Error>(self, text: &str) -> Result<Self::Value, E> {
            if text.len() > BASE64URL_NOPAD.encode_len(crate::OBJECT_LIMIT + 16) {
                return Err(E::custom("oversized data"));
            }
            match BASE64URL_NOPAD.decode(text.as_bytes()) {
                Ok(bytes) => Ok(bytes),
                Err(_) => Err(E::custom("invalid data")),
            }
        }

        fn visit_bytes<E: Error>(self, bytes: &[u8]) -> Result<Self::Value, E> {
            if bytes.len() > crate::OBJECT_LIMIT + 16 {
                return Err(E::custom("oversized data"));
            }
            Ok(bytes.to_vec())
        }
    }
}

/// The wrapping policy is authenticated as part of the header and independent of server credentials.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Cost {
    pub kib: u32,
    pub passes: u32,
}

impl Cost {
    pub const DESKTOP: Self = Self {
        kib: 262144,
        passes: 3,
    };
    pub const PORTABLE: Self = Self {
        kib: 65536,
        passes: 3,
    };

    /// Cap time as well as memory before calling the provider.
    pub fn validate(self) -> Result<()> {
        if matches!(self.kib, 65536 | 131072 | 262144 | 524288) && (3..=6).contains(&self.passes) {
            Ok(())
        } else {
            Err(Error::Invalid)
        }
    }

    /// Run only at setup on a background worker. Keep the memory floor and increase work on fast machines.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn calibrate(self) -> Result<Self> {
        match self.validate() {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let start = std::time::Instant::now();
        let key = match Key::derive(b"public workload calibration", &[0; 16], self) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        drop(key);
        let elapsed = start.elapsed().as_millis().max(1);
        let target = (500 * u128::from(self.passes)).div_ceil(elapsed);
        Ok(Self {
            kib: self.kib,
            passes: target.clamp(u128::from(self.passes), 6) as u32,
        })
    }
}
