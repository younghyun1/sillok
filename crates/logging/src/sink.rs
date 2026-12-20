//! Line-delimited output. An individual batch holds the stream lock for one write and flush.

use crate::Role;
use std::io::{self, Write};

/// The helper and mobile host own private, in-memory diagnostics only.
pub(crate) trait Sink: Send + 'static {
    fn write(&mut self, data: &[u8]) -> io::Result<()>;
}

impl Sink for Role {
    fn write(&mut self, data: &[u8]) -> io::Result<()> {
        match self {
            Self::Relay => flush(io::stdout().lock(), data),
            Self::Helper | Self::Mobile => Ok(()),
            _ => flush(io::stderr().lock(), data),
        }
    }
}

/// Handle short writes, interrupted writes and delayed stream errors explicitly.
fn flush(mut out: impl Write, data: &[u8]) -> io::Result<()> {
    match out.write_all(data) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    out.flush()
}
