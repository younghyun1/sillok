//! Cut before independent compression, and decode only authenticated blocks.
use crate::{
    error::{Error, Result},
    files,
};
use fastcdc::v2020::FastCDC;
use zeroize::Zeroizing;
use zstd::{bulk, zstd_safe};

/// Leave ample headroom under age's plaintext bound even for incompressible input.
pub const MAX: usize = 1024 * 1024;

/// The caller supplies a full lookahead except at EOF.
pub fn cut(data: &[u8]) -> Result<usize> {
    match FastCDC::new(data, 64 * 1024, 256 * 1024, MAX).next() {
        Some(c) if c.length > 0 && c.length <= data.len() => Ok(c.length),
        _ => Err(Error::Database),
    }
}

/// Only new blocks pay for a worker transfer. An unchanged snapshot does no compression.
pub async fn compress(bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    if bytes.is_empty() || bytes.len() > MAX {
        return Err(Error::Limit);
    }
    let data = Zeroizing::new(bytes.to_vec());
    files::blocking(move || {
        let mut out = Zeroizing::new(vec![0; zstd_safe::compress_bound(data.len())]);
        match bulk::compress_to_buffer(&data, &mut out[..], 1) {
            Ok(n) => {
                out.truncate(n);
                Ok(out)
            }
            Err(_) => Err(Error::Compression),
        }
    })
    .await
}

/// Require one nonempty frame of known size. Reject trailing frames, excess output
/// and large windows before returning any bytes to the archive writer.
pub fn decompress(frame: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let size = match zstd_safe::get_frame_content_size(frame) {
        Ok(Some(n)) if n > 0 && n <= MAX as u64 => n as usize,
        _ => return Err(Error::Integrity),
    };
    if zstd_safe::find_frame_compressed_size(frame) != Ok(frame.len()) {
        return Err(Error::Integrity);
    }
    let mut decoder = match bulk::Decompressor::new() {
        Ok(value) => value,
        Err(_) => return Err(Error::Compression),
    };
    if decoder.window_log_max(MAX.ilog2()).is_err() {
        return Err(Error::Compression);
    }
    let mut out = Zeroizing::new(vec![0; size]);
    match decoder.decompress_to_buffer(frame, &mut out[..]) {
        Ok(n) if n == size => Ok(out),
        _ => Err(Error::Integrity),
    }
}
