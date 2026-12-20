//! Check known test strings in stored artifacts without loading the whole archive.
use crate::{Result, fixtures::MARK};
use sillok::storage::path::with_suffix;
use std::{fs::File, io::Read, path::Path};

/// The rollback file is an intentional plaintext positive control.
pub fn inspect(path: &Path) -> Result<()> {
    let control = match contains(&with_suffix(path, ".legacy")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if !control {
        return Err(anyhow::anyhow!("could not verify plaintext control"));
    }
    for suffix in ["", ".keys", "-shm", "-wal", ".trusted"] {
        let file = with_suffix(path, suffix);
        let found = match file.try_exists() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if !found && !matches!(suffix, "" | ".keys") {
            continue;
        }
        let leak = match contains(&file) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if leak {
            return Err(anyhow::anyhow!(
                "synthetic title found in encrypted profile"
            ));
        }
    }
    Ok(())
}

/// Retain the overlap so aligned filesystem reads cannot mask a split match.
fn contains(path: &Path) -> Result<bool> {
    let mut file = match File::open(path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let pattern = memchr::memmem::Finder::new(MARK);
    let mut buffer = vec![0u8; 128 * 1024];
    let mut start = 0;
    loop {
        let count = match file.read(&mut buffer[start..]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if count == 0 {
            return Ok(false);
        }
        let end = start + count;
        if pattern.find(&buffer[..end]).is_some() {
            return Ok(true);
        }
        start = (MARK.len() - 1).min(end);
        buffer.copy_within(end - start..end, 0);
    }
}
