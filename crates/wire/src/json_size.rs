//! Count an encoded value without allocating a second transfer buffer.
use crate::{OBJECT_LIMIT, Result};
use std::io::{self, Write};

/// Local values have no received length. Count their canonical representation.
pub(crate) fn count(value: &impl serde::Serialize) -> Result<usize> {
    let mut count = Size(0);
    match serde_json::to_writer(&mut count, value) {
        Ok(()) => Ok(count.0),
        Err(error) => Err(error.into()),
    }
}

/// Stop an oversized projection at the object limit.
struct Size(usize);

impl Write for Size {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 = self.0.saturating_add(bytes.len());
        if self.0 > OBJECT_LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "page exceeds transfer limit",
            ));
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
