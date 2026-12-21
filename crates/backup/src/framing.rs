//! Reversible byte filtering for custom archives. PostgreSQL 18 and 19 prefix full
//! uncompressed writes with a five-byte length. An insert moves those lengths
//! relative to every following row. Keep their positions in the encrypted header.
use crate::{
    database::{PREFIX, header},
    envelope::MAX_PLAIN,
    error::{Error, Result},
};
use zeroize::Zeroizing;

const MARKS: [[u8; 5]; 2] = [[0, 0, 16, 0, 0], [0, 0, 0, 2, 0]];
const STEPS: [u64; 2] = [4096, 131072];
const FIXED: usize = PREFIX + blake3::OUT_LEN;
const RUN: usize = 12;

/// Keep metadata bounded even when ordinary input happens to contain the same bytes.
/// A run stores (normalized offset << 1 | marker index) and a 32-bit repetition count.
pub struct Layout {
    header: Zeroizing<Vec<u8>>,
    hash: blake3::Hasher,
    position: u64,
    last: Option<(u64, usize, u32)>,
}

impl Layout {
    /// Exclude only the validated creation timestamp from change detection.
    pub fn new(prefix: &[u8]) -> Self {
        let mut bytes = Zeroizing::new(Vec::with_capacity(1024));
        bytes.extend_from_slice(prefix);
        bytes.resize(FIXED, 0);
        let mut hash = blake3::Hasher::new();
        hash.update(&prefix[..12]);
        Self {
            header: bytes,
            hash,
            position: 0,
            last: None,
        }
    }

    /// Incidental matches also round-trip. Leave dense or excessive matches inline.
    fn record(&mut self, at: u64, kind: usize) -> bool {
        if let Some((previous, old, count)) = self.last {
            if at < previous + STEPS[0] {
                return false;
            }
            if kind == old && at == previous + STEPS[kind] {
                let end = self.header.len();
                self.header[end - 4..].copy_from_slice(&(count + 1).to_le_bytes());
                self.last = Some((at, kind, count + 1));
                return true;
            }
        }
        if self.header.len() + RUN > MAX_PLAIN {
            return false;
        }
        self.header
            .extend_from_slice(&((at << 1) | kind as u64).to_le_bytes());
        self.header.extend_from_slice(&1u32.to_le_bytes());
        self.last = Some((at, kind, 1));
        true
    }

    /// Compact fresh input in place, retaining up to four undecided bytes for the
    /// next read. The hash covers each original byte exactly once, including markers.
    pub fn compact(&mut self, data: &mut [u8], eof: bool) -> (usize, usize) {
        let safe = if eof {
            data.len()
        } else {
            data.len().saturating_sub(4)
        };
        let mut start = 0;
        let mut written = 0;
        let mut search = 0;
        while search < data.len() {
            let Some(found) = memchr::memchr2(16, 2, &data[search..]) else {
                break;
            };
            let index = search + found;
            search = index + 1;
            let kind = usize::from(data[index] == 2);
            let Some(offset) = index.checked_sub(2 + kind) else {
                continue;
            };
            if offset < start || !data[offset..].starts_with(&MARKS[kind]) {
                continue;
            }
            let at = self.position + (written + offset - start) as u64;
            if !self.record(at, kind) {
                continue;
            }
            self.hash.update(&data[start..offset + 5]);
            data.copy_within(start..offset, written);
            written += offset - start;
            start = offset + 5;
            search = start;
        }
        let used = safe.max(start);
        self.hash.update(&data[start..used]);
        if start != written {
            data.copy_within(start.., written);
        }
        written += used - start;
        self.position += written as u64;
        (written, data.len() - used)
    }

    /// The digest stays inside the encrypted envelope. Only its keyed tag goes into Git.
    pub fn finish(mut self) -> Zeroizing<Vec<u8>> {
        self.header[PREFIX..FIXED].copy_from_slice(self.hash.finalize().as_bytes());
        self.header
    }
}

/// Streaming inverse. Bound both the distance between inserts and the expanded block.
pub struct Restore<'a> {
    hash: blake3::Hasher,
    digest: &'a [u8],
    runs: std::slice::Iter<'a, [u8; RUN]>,
    next: Option<(u64, usize, u32)>,
    position: u64,
}

impl<'a> Restore<'a> {
    /// Accept only an uncompressed custom archive and complete records.
    pub fn new(bytes: &'a [u8]) -> Result<Self> {
        if bytes.len() < FIXED
            || bytes.len() > MAX_PLAIN
            || !header(bytes)
            || bytes[11] != 0
            || !(bytes.len() - FIXED).is_multiple_of(RUN)
        {
            return Err(Error::Integrity);
        }
        let mut hash = blake3::Hasher::new();
        hash.update(&bytes[..12]);
        let mut state = Self {
            hash,
            digest: &bytes[PREFIX..FIXED],
            runs: bytes[FIXED..].as_chunks::<RUN>().0.iter(),
            next: None,
            position: 0,
        };
        match state.advance(0) {
            Ok(()) => Ok(state),
            Err(error) => Err(error),
        }
    }

    /// Every run starts strictly after the last mark. Never allocate based on a count.
    fn advance(&mut self, minimum: u64) -> Result<()> {
        let Some(bytes) = self.runs.next() else {
            self.next = None;
            return Ok(());
        };
        let (offset, count) = bytes.split_at(8);
        let (Ok(offset), Ok(count)) = (offset.try_into(), count.try_into()) else {
            return Err(Error::Integrity);
        };
        let key = u64::from_le_bytes(offset);
        let count = u32::from_le_bytes(count);
        if key >> 1 < minimum || count == 0 {
            return Err(Error::Integrity);
        }
        self.next = Some((key >> 1, (key & 1) as usize, count));
        Ok(())
    }

    /// Return one contiguous write per block, even with 4 KiB source framing.
    pub fn expand(&mut self, input: &[u8], output: &mut Zeroizing<Vec<u8>>) -> Result<()> {
        use zeroize::Zeroize;
        output.zeroize();
        let end = self.position + input.len() as u64;
        let mut start = 0;
        while let Some((at, kind, n)) = self.next
            && at <= end
        {
            let idx = (at - self.position) as usize;
            output.extend_from_slice(&input[start..idx]);
            output.extend_from_slice(&MARKS[kind]);
            start = idx;
            if n > 1 {
                self.next = Some((at + STEPS[kind], kind, n - 1));
            } else if let Err(error) = self.advance(at + STEPS[0]) {
                return Err(error);
            }
        }
        output.extend_from_slice(&input[start..]);
        self.hash.update(output);
        self.position = end;
        Ok(())
    }

    /// A truncated final run or any change in the original dump fails the entire export.
    pub fn finish(self) -> Result<()> {
        if self.next.is_some() || self.hash.finalize().as_bytes() != self.digest {
            Err(Error::Integrity)
        } else {
            Ok(())
        }
    }
}
