//! Single-file offline recovery for the native clients. Stream an
//! independently keyed SQLCipher image. The kit authenticates its entire
//! ciphertext before SQLite is allowed to interpret a page.
use super::{cipher, files, profile::Vault};
use crate::{error::SillokError as Error, storage::path::with_suffix};
use sillok_wire::{
    box_key::{Cost, Key},
    local::{Backup, Header, Kit},
};
use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
};
use tempfile::{NamedTempFile, TempDir};
use uuid::Uuid;

const MAGIC: &[u8; 16] = b"SILLOK-BACKUP-01";
const MAX_HEADER: usize = 4096;

/// Reject truncation, trailing data and unsupported framing uniformly.
fn invalid() -> Error {
    Error::datashape(
        "invalid_backup",
        "The backup is incomplete, invalid or unsupported.",
    )
}

/// The stage and its temporary journal files are private to this operation.
pub(super) struct Stage {
    pub image: NamedTempFile,
    pub key: Key,
    pub profile: Uuid,
    pub digest: [u8; 32],
    pub directory: TempDir,
}

impl Vault {
    /// Require the current offline recovery key even in an unlocked session.
    /// A copy never includes the OS wrapping key or a usable relay credential.
    pub fn backup_file(&self, destination: &Path, kit: &Kit) -> Result<(), Error> {
        match super::locations::separate(self.path(), destination, "backup_path") {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if destination.exists() || files::enrolled(destination) {
            return Err(Error::invalid("backup_exists", "Choose a new backup file."));
        }
        match self.header.recover(kit) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let key = match Key::random() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let db = match self.prepare(Some(&key)) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let (bytes, digest) = match measure(db.path()) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let envelope = match Backup::create(kit, self.profile(), bytes, digest, &key) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        drop(key);
        let data = match serde_json::to_vec(&envelope) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if data.len() > MAX_HEADER {
            return Err(invalid());
        }
        let mut file = match NamedTempFile::new_in(files::parent(destination)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match file.write_all(MAGIC) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match file.write_all(&(data.len() as u32).to_be_bytes()) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match file.write_all(&data) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let mut source = match File::open(db.path()) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let copied = match io::copy(&mut source, &mut file) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        drop(source);
        drop(db);
        if copied != bytes {
            return Err(invalid());
        }
        match file.as_file().sync_all() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        // Re-read what reached the target filesystem before the single
        // no-clobber rename. This also checks the recovery kit.
        let (mut input, manifest, _) = match read(file.path(), kit) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let stored = match hash(&mut input) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if stored != (manifest.bytes, manifest.digest) || manifest.digest != digest {
            return Err(invalid());
        }
        drop(input);
        files::publish(file, destination, false)
    }

    /// Exercise the same open, replay and signature checks in an isolated
    /// temporary directory. No helper, notifications or network are started.
    pub fn check_backup(source: &Path, kit: &Kit) -> Result<(), Error> {
        Self::check_backup_in(source, kit, &std::env::temp_dir())
    }

    /// Use an app-private scratch directory on sandboxed devices where the
    /// process-wide temporary directory may not be writable.
    pub fn check_backup_in(source: &Path, kit: &Kit, scratch: &Path) -> Result<(), Error> {
        let stage = match Stage::load(source, kit, tempfile::tempdir_in(scratch)) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let temporary = match Kit::generate() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let password = temporary.reveal();
        let header = match Header::create(stage.profile, &password, kit, &stage.key, Cost::PORTABLE)
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match stage.check(header) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(())
    }
}

/// One read of the final ciphertext, independent of the vault size.
fn hash(file: &mut File) -> Result<(u64, [u8; 32]), Error> {
    let mut state = blake3::Hasher::new();
    let size = match io::copy(file, &mut state) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok((size, *state.finalize().as_bytes()))
}

fn measure(path: &Path) -> Result<(u64, [u8; 32]), Error> {
    let mut file = match File::open(path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    hash(&mut file)
}

/// Authenticate the expected size before writing any restored content.
fn read(path: &Path, kit: &Kit) -> Result<(File, Backup, Key), Error> {
    let mut input = match File::open(path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let info = match input.metadata() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !info.is_file() {
        return Err(invalid());
    }
    let mut magic = [0u8; 16];
    let mut length = [0u8; 4];
    match input.read_exact(&mut magic) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match input.read_exact(&mut length) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let len = u32::from_be_bytes(length) as usize;
    if magic != *MAGIC || !(1..=MAX_HEADER).contains(&len) {
        return Err(invalid());
    }
    let mut data = vec![0; len];
    match input.read_exact(&mut data) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let backup = match serde_json::from_slice::<Backup>(&data) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if info.len().checked_sub((len + 20) as u64) != Some(backup.bytes) {
        return Err(invalid());
    }
    let key = match backup.open(kit) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok((input, backup, key))
}

impl Stage {
    /// Only an authenticated local file is placed on disk. Verify the bytes
    /// actually written before opening SQLite, including concurrent changes.
    pub fn load(source: &Path, kit: &Kit, directory: io::Result<TempDir>) -> Result<Self, Error> {
        let directory = match directory {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let (input, backup, key) = match read(source, kit) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut image = match NamedTempFile::new_in(directory.path()) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let copied = match io::copy(&mut input.take(backup.bytes + 1), &mut image) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if copied != backup.bytes {
            return Err(invalid());
        }
        match image.as_file().sync_all() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let actual = match measure(image.path()) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if actual != (backup.bytes, backup.digest) {
            return Err(invalid());
        }
        Ok(Self {
            image,
            key,
            digest: backup.digest,
            profile: backup.profile,
            directory,
        })
    }

    /// Bind the staged image to the supplied header. Return only after
    /// all WAL frames are on the image and the SQLite connection has closed.
    pub fn check(self, header: Header) -> Result<(NamedTempFile, TempDir, Header), Error> {
        let path = self.image.path();
        match files::write(&with_suffix(path, ".keys"), &header, false) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let vault = match Vault::open(path, header, self.key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match vault.doctor() {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match cipher::checkpoint(&vault.conn) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let Vault { header, .. } = vault;
        Ok((self.image, self.directory, header))
    }
}
