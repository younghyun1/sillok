//! Evict only a disposable executable inode and prove the pages are absent before each spawn.
//! The helper, encrypted database, fonts and shared libraries retain their normal cache state.

use crate::{Result, metrics::Distribution};
use rustix::fs::{Advice, fadvise};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

/// Keep kernel-cache accounting outside the timed path. An unavailable observation
/// invalidates a run instead of turning warm launches into apparently cold ones.
fn pages(path: &Path) -> Result<u64> {
    let output = match Command::new("fincore")
        .args(["-nrb", "-o", "PAGES", "--"])
        .arg(path)
        .env("LC_ALL", "C")
        .output()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !output.status.success() {
        return Err(anyhow::anyhow!(
            "fincore could not inspect the disposable desktop image"
        ));
    }
    let count = match std::str::from_utf8(&output.stdout) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let value = match count.trim().parse::<u64>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(value)
}

/// Prepare a separate file, close the writer before exec and retain one read-only descriptor.
pub(super) fn collect(
    source: &Path,
    home: &Path,
    count: u16,
    mut launch: impl FnMut(&Path) -> Result<u64>,
) -> Result<Value> {
    if count == 0 {
        return Ok(Value::Null);
    }
    let temp = match crate::isolated::workspace().tempdir_in(home) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let path = temp.path().join("sillok-desktop");
    let bytes = match fs::copy(source, &path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let file = match fs::File::open(&path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match file.sync_all() {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let mut observations = Vec::with_capacity(count.into());
    let mut resident = Vec::with_capacity(count.into());
    for _ in 0..count {
        match fadvise(&file, 0, None, Advice::DontNeed) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let cached = match pages(&path) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if cached != 0 {
            return Err(anyhow::anyhow!(
                "{cached} executable pages still resident, choose a disk-backed --parent"
            ));
        }
        let elapsed = match launch(&path) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let loaded = match pages(&path) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if loaded == 0 {
            return Err(anyhow::anyhow!("no executable pages observed after launch"));
        }
        resident.push(loaded);
        observations.push(elapsed);
    }
    drop(file);
    match temp.close() {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(json!({
        "image_bytes":bytes, "pages_before":0, "pages_after":resident,
        "launch_us":Distribution::report(observations)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Disabled runs do not require fincore, an executable or a writable directory.
    #[test]
    fn disabled_does_no_io() -> Result<()> {
        let report = match collect(Path::new(""), Path::new(""), 0, |_| {
            Err(anyhow::anyhow!("unexpected launch"))
        }) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert!(report.is_null());
        Ok(())
    }
}
