//! Fresh per-direction challenges authenticate the two local processes without sending the session capability.

use crate::error::SillokError as Error;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use uuid::Uuid;
use zeroize::Zeroize;

/// The authenticated protocol version is part of every handshake.
pub(super) const MAGIC: &[u8; 8] = b"SILLOK03";
const HELLO: usize = MAGIC.len() + 32;
use super::protection::Exchange;

/// Unrelated to the profile's content keys. Discarded on explicit lock.
#[derive(Serialize, Deserialize)]
pub struct Session {
    pub instance: Uuid,
    capability: [u8; 32],
}

impl Drop for Session {
    fn drop(&mut self) {
        self.capability.zeroize();
    }
}

impl Session {
    /// Rotate both the endpoint name and access proof at every unlock.
    pub fn new() -> Result<Self, Error> {
        let capability = match random() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self {
            instance: Uuid::new_v4(),
            capability,
        })
    }

    /// Only write a request body after authenticating the bound helper.
    pub fn client(&self, mut socket: impl Read + Write) -> Result<Exchange, Error> {
        let first = match random() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut hello = [0; HELLO];
        hello[..MAGIC.len()].copy_from_slice(MAGIC);
        hello[MAGIC.len()..].copy_from_slice(&first);
        match socket.write_all(&hello) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let mut reply = [[0; 32]; 2];
        match socket.read_exact(reply.as_flattened_mut()) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let [second, mac] = reply;
        if self.tag(b"server", &first, &second) != blake3::Hash::from_bytes(mac) {
            return Err(denied());
        }
        match socket.write_all(self.tag(b"client", &first, &second).as_bytes()) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Exchange::derive(&self.capability, self.instance, &first, &second)
    }

    /// Check protocol version and both challenges before parsing application data.
    pub fn server(&self, mut socket: impl Read + Write) -> Result<Exchange, Error> {
        let mut hello = [0; HELLO];
        match socket.read_exact(&mut hello) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let first = match hello.split_last_chunk::<32>() {
            Some((version, challenge)) if version == MAGIC => challenge,
            _ => {
                return Err(Error::operation(
                    "ipc_version",
                    "Local protocol version mismatch.",
                ));
            }
        };
        let second = match random() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let reply = [second, *self.tag(b"server", first, &second).as_bytes()];
        match socket.write_all(reply.as_flattened()) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let mut mac = [0; 32];
        match socket.read_exact(&mut mac) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        if self.tag(b"client", first, &second) != blake3::Hash::from_bytes(mac) {
            return Err(denied());
        }
        Exchange::derive(&self.capability, self.instance, first, &second)
    }

    /// Fixed sizes and distinct role strings bind the transcript to a single direction.
    fn tag(&self, role: &[u8; 6], first: &[u8; 32], second: &[u8; 32]) -> blake3::Hash {
        blake3::Hasher::new_keyed(&self.capability)
            .update(MAGIC)
            .update(self.instance.as_bytes())
            .update(role)
            .update(first)
            .update(second)
            .finalize()
    }
}

/// A stable neutral error for stale credentials.
pub fn denied() -> Error {
    Error::operation("ipc_denied", "Local session authentication failed.")
}

/// Use OS entropy independently of archive IDs and the local password.
fn random() -> Result<[u8; 32], Error> {
    let mut bytes = [0; 32];
    match getrandom::fill(&mut bytes) {
        Ok(()) => Ok(bytes),
        Err(error) => Err(std::io::Error::other(error).into()),
    }
}
