//! Bounded local messages. The decoder is never run on unauthenticated network input.

use crate::error::SillokError as Error;
use serde::{Serialize, de::DeserializeOwned};
use std::io::{Read, Write};
use zeroize::{Zeroize, Zeroizing};

/// Clear every byte that may contain plaintext, including partial reads and
/// authentication errors. Only ciphertext can be present outside this borrow.
struct Payload<'a>(&'a mut [u8]);
impl Drop for Payload<'_> {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

pub const INBOUND: usize = 2 * 1024 * 1024;
pub const OUTBOUND: usize = 8 * 1024 * 1024;
pub(super) const PREFIX: usize = size_of::<u32>();
/// One small frame fits most commands, acknowledgement replies and generation watches.
pub(super) const SMALL: usize = 512;

/// Enforce the response cap during serialization, including legacy JSON outcomes.
struct Buffer {
    bytes: Zeroizing<Vec<u8>>,
    limit: usize,
}

impl Write for Buffer {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if data.len() > self.limit.saturating_sub(self.bytes.len()) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "message exceeds local frame limit",
            ));
        }
        self.bytes.extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Big endian length prefix, followed by one complete JSON document.
pub fn send(writer: &mut impl Write, value: &impl Serialize, limit: usize) -> Result<(), Error> {
    let mut bytes = match encode(value, limit) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    write(writer, &mut bytes)
}

/// Only bootstrap pipes carry an unsealed frame. All local socket calls seal the same bounded encoding.
pub(super) fn encode(value: &impl Serialize, limit: usize) -> Result<Zeroizing<Vec<u8>>, Error> {
    // Reserve the prefix before serializing. Even a named pipe with no vectored
    // writes can send the complete frame without moving the payload.
    let mut bytes = Zeroizing::new(Vec::with_capacity(SMALL));
    bytes.extend_from_slice(&[0; PREFIX]);
    let mut frame = Buffer {
        bytes,
        limit: limit.saturating_add(PREFIX),
    };
    match serde_json::to_writer(&mut frame, value) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(frame.bytes)
}

/// Transfer an already encoded frame.
pub(super) fn write(writer: &mut impl Write, bytes: &mut [u8]) -> Result<(), Error> {
    let (header, body) = match bytes.split_first_chunk_mut::<PREFIX>() {
        Some(value) => value,
        None => return Err(sillok_core::Error::Limit.into()),
    };
    let length = match u32::try_from(body.len()) {
        Ok(n) => n,
        Err(_) => return Err(sillok_core::Error::Limit.into()),
    };
    *header = length.to_be_bytes();
    match writer.write_all(bytes) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match writer.flush() {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// A bootstrap pipe must leave any following bytes for the next consumer.
pub fn read<T: DeserializeOwned>(reader: &mut impl Read, limit: usize) -> Result<T, Error> {
    receive::<PREFIX, T>(reader, limit, |bytes| decode(bytes))
}

/// A sealed direction only ever carries one message. Read ahead into a small
/// stack buffer so a short request needs one read and no heap frame. Bootstrap
/// pipes use exactly PREFIX bytes of lookahead, preserving stream boundaries.
pub(super) fn receive<const N: usize, T>(
    reader: &mut impl Read,
    limit: usize,
    process: impl FnOnce(&mut [u8]) -> Result<T, Error>,
) -> Result<T, Error> {
    let mut initial = [0; N];
    let mut used = 0;
    while used < PREFIX {
        match reader.read(&mut initial[used..]) {
            Ok(0) => return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into()),
            Ok(n) => used += n,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        }
    }
    let (header, body) = match initial.split_first_chunk_mut::<PREFIX>() {
        Some(value) => value,
        None => return Err(sillok_core::Error::Limit.into()),
    };
    let size = u32::from_be_bytes(*header) as usize;
    let received = used - PREFIX;
    if size == 0 || size > limit || received > size || received > body.len() {
        return Err(sillok_core::Error::Limit.into());
    }
    let mut large;
    let bytes = if size <= body.len() {
        &mut body[..size]
    } else {
        // Sealed frames copy at most one small ciphertext fragment. The
        // bootstrap path has received only a length and copies no payload.
        large = vec![0; size];
        large[..received].copy_from_slice(&body[..received]);
        large.as_mut_slice()
    };
    let bytes = Payload(bytes);
    if received < size {
        match reader.read_exact(&mut bytes.0[received..]) {
            Ok(()) => {}
            Err(error) => return Err(error.into()),
        }
    }
    process(bytes.0)
}

/// Decrypted bytes are valid only for the duration of this call.
pub(super) fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, Error> {
    let result = match serde_json::from_slice(bytes) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(result)
}
