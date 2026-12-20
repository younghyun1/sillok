//! Own one pathname for the lifetime of the listener. Never unlink an unrelated file.
use crate::error::{Error, Result};
use rustix::fs::OFlags;
use std::{
    fs::{self, File, Metadata, OpenOptions, Permissions},
    io::{ErrorKind, Read, Seek, Write},
    os::unix::{
        fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        net::UnixListener,
    },
    path::{Path, PathBuf},
};

const MAGIC: &[u8; 8] = b"SLKsock1";

/// Keep a private lock across serving and cleanup. The inode record survives abnormal shutdown.
pub(super) struct Lease {
    path: PathBuf,
    id: [u8; 16],
    lock: File,
}

/// Attributes must come from the directory entry itself, never a symlink target.
fn identity(path: &Path) -> Result<Option<[u8; 16]>> {
    let meta = match fs::symlink_metadata(path) {
        Ok(value) => value,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if !meta.file_type().is_socket() || !ours(&meta) {
        return Err(Error::Config);
    }
    let mut id = [0; 16];
    id[..8].copy_from_slice(&meta.dev().to_be_bytes());
    id[8..].copy_from_slice(&meta.ino().to_be_bytes());
    Ok(Some(id))
}

fn ours(meta: &Metadata) -> bool {
    meta.uid() == rustix::process::geteuid().as_raw()
}

/// A stale socket can be reclaimed only when its creator released the same lock.
fn reserve(path: &Path) -> Result<File> {
    let mut name = path.as_os_str().to_owned();
    name.push(".lock");
    let mut options = OpenOptions::new();
    options
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32);
    let (mut lock, created) = match options.create_new(true).open(&name) {
        Ok(value) => (value, true),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            let existing = match options.create_new(false).open(&name) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            (existing, false)
        }
        Err(error) => return Err(error.into()),
    };
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return Err(Error::Busy),
        Err(std::fs::TryLockError::Error(error)) => return Err(error.into()),
    }
    let meta = match lock.metadata() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !meta.is_file() || !ours(&meta) || meta.nlink() != 1 || meta.mode() & 0o077 != 0 {
        return Err(Error::Config);
    }
    if created {
        match lock.write_all(MAGIC) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    } else {
        let mut magic = [0u8; 8];
        if !matches!(meta.len(), 8 | 24) {
            return Err(Error::Config);
        }
        match lock.read_exact(&mut magic) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        if &magic != MAGIC {
            return Err(Error::Config);
        }
    }
    let present = match identity(path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if let Some(current) = present {
        let mut previous = [0u8; 16];
        if meta.len() != 24 {
            return Err(Error::Config);
        }
        match lock.read_exact(&mut previous) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        if current != previous {
            return Err(Error::Config);
        }
        match fs::remove_file(path) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match lock.seek(std::io::SeekFrom::Start(8)) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(lock)
}

impl Lease {
    /// A group can traverse a 0750 directory for a local proxy. Only the owner can replace entries.
    pub(super) fn bind(path: PathBuf) -> Result<(UnixListener, Self)> {
        let Some(parent) = path.parent() else {
            return Err(Error::Config);
        };
        let dir = match fs::symlink_metadata(parent) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if !path.is_absolute() || !dir.is_dir() || !ours(&dir) || dir.mode() & 0o027 != 0 {
            return Err(Error::Config);
        }
        let lock = match reserve(&path) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let listener = match UnixListener::bind(&path) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let id = match identity(&path) {
            Ok(Some(value)) => value,
            Ok(None) => return Err(Error::Config),
            Err(error) => return Err(error),
        };
        let mut lease = Self { path, id, lock };
        match listener.set_nonblocking(true) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let mode = if dir.mode() & 0o010 != 0 {
            let socket = match fs::symlink_metadata(&lease.path) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if socket.gid() != dir.gid() {
                return Err(Error::Config);
            }
            0o660
        } else {
            0o600
        };
        match fs::set_permissions(&lease.path, Permissions::from_mode(mode)) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match lease.lock.write_all(&id) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match lease.lock.set_len(24) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok((listener, lease))
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        match identity(&self.path) {
            Ok(Some(id)) if id == self.id => {
                if let Err(error) = fs::remove_file(&self.path) {
                    tracing::warn!(kind = ?error.kind(), "Cannot remove relay socket");
                    return;
                }
            }
            Ok(None) => {}
            _ => tracing::warn!("Leaving a replaced socket path untouched"),
        }
        if let Err(error) = self.lock.set_len(8) {
            tracing::warn!(kind = ?error.kind(), "Cannot retire relay socket record");
        }
    }
}
