//! Publish credentials and receipts with owner-only permissions and explicit durability.
use crate::error::{Error, Result};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::Path,
};
use tempfile::NamedTempFile;
use zeroize::Zeroizing;

/// Disallow symlinks, shared credentials and hostile pre-existing state directories.
pub fn check(path: &Path, directory: bool) -> Result<()> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !path.is_absolute()
        || if directory {
            !metadata.is_dir()
        } else {
            !metadata.is_file()
        }
    {
        return Err(Error::Config);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.uid() != rustix::process::geteuid().as_raw() || metadata.mode() & 0o077 != 0 {
            return Err(Error::Config);
        }
    }
    Ok(())
}

/// The backup destination belongs outside both the source tree and the deployment checkout.
pub fn directory(path: &Path, existing: bool) -> Result<()> {
    let Some(parent) = path.parent() else {
        return Err(Error::Config);
    };
    let absolute = match parent.canonicalize() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !cfg!(unix) || !path.is_absolute() || absolute.ancestors().any(|p| p.join(".git").exists()) {
        return Err(Error::Config);
    }
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(path) {
        Ok(()) => {}
        Err(error) if existing && error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    if path.join(".git").exists() {
        return Err(Error::Config);
    }
    check(path, true)
}

/// Refuse an existing file even in a fresh recovery directory.
pub fn create(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.create_new(true).write(true).open(path) {
        Ok(value) => Ok(value),
        Err(error) => Err(error.into()),
    }
}

/// Write an exclusive credential or a trusted verification pin.
pub fn new_file(path: &Path, data: &[u8]) -> Result<()> {
    let mut file = match create(path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match file.write_all(data).and_then(|()| file.sync_all()) {
        Ok(()) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// Read a bounded credential into memory cleared on all exits.
pub fn read(path: &Path, private: bool) -> Result<Zeroizing<Vec<u8>>> {
    if private {
        match check(path, false) {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
    }
    let file = match File::open(path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut buf = Zeroizing::new(Vec::with_capacity(16385));
    match file.take(16385).read_to_end(&mut buf) {
        Ok(1..=16384) => Ok(buf),
        _ => Err(Error::Config),
    }
}

/// Only public and deployment metadata uses JSON. Secret seeds are fixed-width binary.
pub fn json<T: DeserializeOwned>(path: &Path, private: bool) -> Result<T> {
    let data = match read(path, private) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match serde_json::from_slice(&data) {
        Ok(value) => Ok(value),
        Err(_) => Err(Error::Config),
    }
}

/// Sync the directory after rename so the new generation survives power loss.
pub fn sync(dir: &Path) -> Result<()> {
    match File::open(dir).and_then(|file| file.sync_all()) {
        Ok(()) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// Replace the last receipt atomically. The pending tip is durable before a push begins.
pub fn replace(path: &Path, value: &impl Serialize) -> Result<()> {
    let raw = match serde_json::to_vec(value) {
        Ok(data) => data,
        Err(_) => return Err(Error::Config),
    };
    atomic(path, &raw)
}

/// Publish a local receipt or shallow boundary with a single durable rename.
pub fn atomic(path: &Path, raw: &[u8]) -> Result<()> {
    let Some(parent) = path.parent() else {
        return Err(Error::Config);
    };
    let mut file = match NamedTempFile::new_in(parent) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if let Err(error) = file.write_all(raw) {
        return Err(error.into());
    }
    if let Err(error) = file.as_file().sync_all() {
        return Err(error.into());
    }
    match file.persist(path) {
        Ok(_) => sync(parent),
        Err(error) => Err(error.error.into()),
    }
}

/// Offload blocking filesystem operations from the async subprocess loop.
pub async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result,
        Err(_) => Err(Error::Worker),
    }
}
