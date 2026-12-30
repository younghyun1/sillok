//! A bounded, device-local spool. Only the public recipient and ciphertext live outside SQLCipher.
use super::{credentials, files, profile::Vault, submissions::Submission};
use crate::{
    error::SillokError as Error,
    storage::{lock::FileLock, path::with_suffix},
};
use sillok_wire::{OBJECT_LIMIT, device::Device};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

const MAX_FILES: usize = 1024;
const MAX_BYTES: u64 = 64 << 20;

/// Separate profiles even when a pathname is reused after restore.
fn directory(path: &Path, profile: Uuid) -> PathBuf {
    with_suffix(path, &format!(".inbox-{profile}"))
}

/// Publish no archive identifiers or read capability.
pub(super) fn prepare(
    path: &Path,
    profile: Uuid,
    device: &Device,
    work: Uuid,
) -> Result<(), Error> {
    let dir = directory(path, profile);
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(&dir) {
        Ok(()) =>
        {
            #[cfg(unix)]
            if let Err(error) = files::sync_parent(&dir) {
                return Err(error);
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    let _guard = match acquire(&dir) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let address = dir.join("recipient");
    let recipient = (device.identity().recipient, work_tag(profile, work));
    if matches!(files::header::<(String,[u8;32])>(&address),Ok(value) if value==recipient) {
        return Ok(());
    }
    files::write(&address, &recipient, true)
}

/// A newly linked Work slot must never receive submissions for its predecessor.
fn work_tag(profile: Uuid, work: Uuid) -> [u8; 32] {
    let mut hash = blake3::Hasher::new();
    hash.update(profile.as_bytes());
    hash.update(work.as_bytes());
    *hash.finalize().as_bytes()
}

/// The lock serializes sequence allocation, quota checks and unlock sweeps.
fn acquire(dir: &Path) -> Result<FileLock, Error> {
    match dir.symlink_metadata() {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => {
            return Err(Error::operation(
                "invalid_inbox",
                "Invalid inbox directory.",
            ));
        }
        Err(error) => return Err(error.into()),
    }
    FileLock::acquire(&dir.join("lock"), Duration::from_secs(5))
}

/// Sequence numbers, independent of clock adjustments, preserve parent-before-child order.
fn pending(dir: &Path) -> Result<(Vec<u64>, u64), Error> {
    let iter = match fs::read_dir(dir) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut ids = Vec::new();
    let mut bytes = 0u64;
    for entry in iter {
        let entry = match entry {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let name = entry.file_name();
        let id = match name
            .to_str()
            .and_then(|s| s.strip_suffix(".age"))
            .and_then(|s| s.parse::<u64>().ok())
        {
            Some(id) if name == format!("{id}.age").as_str() => id,
            _ => continue,
        };
        match entry.metadata() {
            Ok(meta) if meta.is_file() => bytes = bytes.saturating_add(meta.len()),
            Ok(_) => continue,
            Err(error) => return Err(error.into()),
        }
        if ids.len() >= MAX_FILES {
            return Err(full());
        }
        ids.push(id);
    }
    ids.sort_unstable();
    Ok((ids, bytes))
}

fn full() -> Error {
    Error::operation(
        "inbox_full",
        "Unlock Sillok to process pending submissions before adding more.",
    )
}

/// Acknowledge only after both the packet and its directory entry are durable.
pub(crate) fn enqueue(path: &Path, submission: Submission) -> Result<(), Error> {
    if let Err(error) = submission.validate() {
        return Err(error);
    }
    let profile = match credentials::read_header(path) {
        Ok(header) => header.profile,
        Err(error) => return Err(error),
    };
    let dir = directory(path, profile);
    let (recipient, tag) = match files::header::<(String, [u8; 32])>(&dir.join("recipient")) {
        Ok(value) => value,
        Err(Error::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(Error::operation(
                "vault_locked",
                "Unlock once with the updated helper to enable locked submissions.",
            ));
        }
        Err(error) => return Err(error),
    };
    let packet = match sillok_wire::inbox::seal(&recipient, &(profile, tag, submission)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let guard = match acquire(&dir) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let (ids, bytes) = match pending(&dir) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if ids.len() >= MAX_FILES || bytes.saturating_add(packet.len() as u64) > MAX_BYTES {
        return Err(full());
    }
    let next = match ids.last() {
        None => 1,
        Some(id) => match id.checked_add(1) {
            Some(value) => value,
            None => return Err(full()),
        },
    };
    let mut file = match tempfile::NamedTempFile::new_in(&dir) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if let Err(error) = file.write_all(&packet) {
        return Err(error.into());
    }
    let result = files::publish(file, &dir.join(format!("{next}.age")), false);
    drop(guard);
    result
}

impl Vault {
    /// Retry retained packets independently. Corruption must never prevent unlocking.
    pub fn drain_inbox(&mut self) -> Result<(), Error> {
        let dir = directory(self.path(), self.profile());
        let guard = match acquire(&dir) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let (ids, _) = match pending(&dir) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut failed = false;
        for id in ids {
            let path = dir.join(format!("{id}.age"));
            if let Err(error) = self.ingest(&path) {
                tracing::warn!(code = error.code(), "Retained pending submission");
                failed = true;
            }
        }
        drop(guard);
        if failed {
            return Err(Error::operation(
                "inbox_pending",
                "Some submissions could not be applied and remain encrypted for retry.",
            ));
        }
        Ok(())
    }

    /// Delete only after the normal archive transaction commits.
    fn ingest(&mut self, path: &Path) -> Result<(), Error> {
        let packet = match files::read(path, OBJECT_LIMIT as u64) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let submission = match self
            .device
            .open_submission::<(Uuid, [u8; 32], Submission)>(&packet)
        {
            Ok((profile, tag, value))
                if profile == self.profile()
                    && (!matches!(value, Submission::Work(..))
                        || tag == work_tag(profile, self.work)) =>
            {
                value
            }
            Ok(_) => return Err(sillok_wire::Error::Scope.into()),
            Err(error) => return Err(error.into()),
        };
        if let Err(error) = submission.apply(self) {
            return Err(error);
        }
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}
