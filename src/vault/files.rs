//! Durable private file operations for vault enrollment and password rotation.

use crate::{error::SillokError as Error, storage::path::with_suffix};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::Path,
};
use tempfile::NamedTempFile;

/// A marker takes precedence over SQLite sniffing, including interrupted upgrades.
pub fn enrolled(path: &Path) -> bool {
    with_suffix(path, ".keys").exists()
        || (path.exists() && with_suffix(path, ".restoring").exists())
        || with_suffix(path, ".key-change").exists()
        || with_suffix(path, ".upgrade").exists()
}

/// All replacements use a temporary file in the target directory.
pub fn parent(path: &Path) -> &Path {
    match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    }
}

/// Make directory entry changes durable on platforms supporting directory fsync.
pub fn sync_parent(path: &Path) -> Result<(), Error> {
    #[cfg(unix)]
    {
        let directory = match File::open(parent(path)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match directory.sync_all() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    #[cfg(not(unix))]
    {
        let file = match File::options().write(true).open(path) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match file.sync_all() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// Persist with an explicit choice about replacing an existing entry.
pub fn publish(file: NamedTempFile, path: &Path, replace: bool) -> Result<(), Error> {
    match file.as_file().sync_all() {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let result = if replace {
        file.persist(path)
    } else {
        file.persist_noclobber(path)
    };
    match result {
        Ok(handle) => drop(handle),
        Err(error) => return Err(error.error.into()),
    }
    sync_parent(path)
}

/// Write a bounded header, never a raw secret.
pub fn write(path: &Path, value: &impl Serialize, replace: bool) -> Result<(), Error> {
    let mut file = match NamedTempFile::new_in(parent(path)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match serde_json::to_writer(&mut file, value) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match file.flush() {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    publish(file, path, replace)
}

/// Cap sidecar reads even under concurrent replacement.
pub fn read(path: &Path, limit: u64) -> Result<Vec<u8>, Error> {
    let file = match File::open(path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut bytes = Vec::new();
    match file.take(limit + 1).read_to_end(&mut bytes) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    if bytes.len() as u64 > limit {
        return Err(Error::invalid(
            "oversized_file",
            "file exceeds its size limit",
        ));
    }
    Ok(bytes)
}

/// Deserialize one header with a fixed allocation bound.
pub fn header<T: DeserializeOwned>(path: &Path) -> Result<T, Error> {
    let bytes = match read(path, 32768) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let header = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(header)
}

/// Preserve the legacy sidecars as inert bytes, including any unknown future fields.
pub fn sidecar(path: &Path, suffix: &str) -> Result<Option<Vec<u8>>, Error> {
    match read(&with_suffix(path, suffix), 65536) {
        Ok(data) => Ok(Some(data)),
        Err(Error::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Stream an already closed or exclusively checkpointed database into a new private file.
pub fn copy(source: &Path, target: &Path) -> Result<(), Error> {
    let mut input = match File::open(source) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut out = match NamedTempFile::new_in(parent(target)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match std::io::copy(&mut input, &mut out) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    drop(input);
    publish(out, target, false)
}

/// Verify that an older client has not changed the source after an interrupted switch.
pub fn digest(path: &Path) -> Result<String, Error> {
    let mut file = match fs::File::open(path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut hasher = blake3::Hasher::new();
    match std::io::copy(&mut file, &mut hasher) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(hasher.finalize().to_hex().to_string())
}

/// Preserve the verified inode on the same filesystem. Only a cross-volume destination
/// requires a second copy and an additional SQLCipher integrity check at the destination.
pub(super) fn install_snapshot(file: NamedTempFile, target: &Path) -> Result<bool, Error> {
    match file.as_file().sync_all() {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match file.persist_noclobber(target) {
        Ok(handle) => {
            drop(handle);
            match sync_parent(target) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            Ok(false)
        }
        Err(failure) if failure.error.kind() == std::io::ErrorKind::CrossesDevices => {
            match copy(failure.file.path(), target) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            Ok(true)
        }
        Err(failure) => Err(failure.error.into()),
    }
}
