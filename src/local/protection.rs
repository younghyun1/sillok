//! One authenticated request and response per local connection. No archive keys enter the IPC codec.

use super::{
    auth::{MAGIC, denied},
    frame,
};
use crate::error::SillokError as Error;
use aws_lc_rs::aead::{AES_256_GCM, Aad, Nonce, RandomizedNonceKey};
use serde::{Serialize, de::DeserializeOwned};
use std::io::{Read, Write};
use uuid::Uuid;
use zeroize::Zeroizing;

const NONCE: usize = 12;
const TAG: usize = 16;

/// One key per direction. Consuming the key prevents a second frame on the same request.
pub struct Direction(RandomizedNonceKey);
pub struct Exchange {
    pub request: Direction,
    pub response: Direction,
}

impl Exchange {
    /// Both independent challenges and the ephemeral session bind each key to this connection.
    pub(super) fn derive(
        secret: &[u8; 32],
        instance: Uuid,
        client: &[u8; 32],
        server: &[u8; 32],
    ) -> Result<Self, Error> {
        let mut material = Zeroizing::new([0u8; 112]);
        material[..32].copy_from_slice(secret);
        material[32..48].copy_from_slice(instance.as_bytes());
        material[48..80].copy_from_slice(client);
        material[80..].copy_from_slice(server);
        let direction = |context: &str| {
            let key = Zeroizing::new(blake3::derive_key(context, material.as_slice()));
            match RandomizedNonceKey::new(&AES_256_GCM, key.as_slice()) {
                Ok(value) => Ok(Direction(value)),
                Err(_) => Err(denied()),
            }
        };
        let request = match direction("Sillok IPC v3 request key") {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let response = match direction("Sillok IPC v3 response key") {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self { request, response })
    }
}

impl Direction {
    /// The provider generates the nonce. Keep the body in one zeroizing buffer.
    pub fn send(
        self,
        writer: &mut impl Write,
        value: &impl Serialize,
        limit: usize,
    ) -> Result<(), Error> {
        let mut bytes = match frame::encode(value, limit) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let nonce = match self
            .0
            .seal_in_place_append_tag(Aad::from(MAGIC), &mut *bytes)
        {
            Ok(value) => value,
            Err(_) => return Err(denied()),
        };
        bytes.extend_from_slice(nonce.as_ref());
        frame::write(writer, &bytes)
    }

    /// Authenticate before parsing even a single application field.
    pub fn read<T: DeserializeOwned>(
        self,
        reader: &mut impl Read,
        limit: usize,
    ) -> Result<T, Error> {
        let mut bytes = match frame::receive(reader, limit.saturating_add(NONCE + TAG)) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if bytes.len() <= NONCE + TAG {
            return Err(denied());
        }
        let at = bytes.len() - NONCE;
        let (ciphertext, nonce) = bytes.split_at_mut(at);
        let nonce = match Nonce::try_assume_unique_for_key(nonce) {
            Ok(value) => value,
            Err(_) => return Err(denied()),
        };
        let clear = match self.0.open_in_place(nonce, Aad::from(MAGIC), ciphertext) {
            Ok(value) => value,
            Err(_) => return Err(denied()),
        };
        frame::decode(clear)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// The transcript, direction and frame integrity are all required for decoding.
    #[test]
    fn framed_calls_are_bound_to_their_authenticated_request() -> Result<(), Error> {
        let id = Uuid::new_v4();
        let keys = |byte| Exchange::derive(&[3; 32], id, &[2; 32], &[byte; 32]);
        let mut data = Vec::new();
        let tx = match keys(4) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match tx.request.send(&mut data, &"confidential", 120) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        assert!(!data.windows(12).any(|w| w == b"confidential"));
        let rx = match keys(4) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let clear = match rx.request.read::<String>(&mut data.as_slice(), 120) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(clear, "confidential");
        assert!(
            rx.response
                .read::<String>(&mut data.as_slice(), 120)
                .is_err()
        );
        let other = match keys(7) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert!(
            other
                .request
                .read::<String>(&mut data.as_slice(), 120)
                .is_err()
        );
        if let Some(last) = data.last_mut() {
            *last ^= 1;
        }
        let rx = match keys(4) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert!(
            rx.request
                .read::<String>(&mut data.as_slice(), 120)
                .is_err()
        );
        Ok(())
    }
}
