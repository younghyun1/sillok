//! Random credentials and private deployment directory checks shared by optional services.

use data_encoding::{BASE64URL_NOPAD, Encoding, HEXLOWER};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

/// Each role receives an independent 256-bit random secret.
pub(super) fn token() -> io::Result<Zeroizing<String>> {
    random(&BASE64URL_NOPAD)
}

/// WAL-G reads hex while account and database credentials use the URL-safe alphabet.
pub(super) fn wal_key() -> io::Result<Zeroizing<String>> {
    random(&HEXLOWER)
}

/// Encode directly from a temporary scratch buffer. Clear both representations on drop.
fn random(encoding: &Encoding) -> io::Result<Zeroizing<String>> {
    let mut key = Zeroizing::new([0; 32]);
    if getrandom::fill(key.as_mut()).is_err() {
        return Err(io::Error::other("Secure random generator unavailable"));
    }
    Ok(Zeroizing::new(encoding.encode(key.as_ref())))
}

/// Each Compose service mounts individual files as different users. Only the owner may traverse the directory.
pub(super) fn write(dir: &Path, name: &str, value: &str) -> io::Result<()> {
    file(dir, name, value, 0o444)
}

/// Standalone installations keep all credentials private to the provisioning account.
pub(super) fn private(dir: &Path, name: &str, value: &str) -> io::Result<()> {
    file(dir, name, value, 0o400)
}

fn file(dir: &Path, name: &str, value: &str, mode: u32) -> io::Result<()> {
    let path = dir.join(name);
    let mut options = fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    #[cfg(not(unix))]
    let _ = mode;
    let mut file = match options.write(true).create_new(true).open(path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match file.write_all(value.as_bytes()) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match file.sync_all() {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        match file.set_permissions(fs::Permissions::from_mode(mode)) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Keep credentials outside source control in the private directory created at initial setup.
pub(super) fn existing(directory: &Path) -> io::Result<PathBuf> {
    if !cfg!(unix) || !directory.is_absolute() {
        return Err(io::Error::other("Specify a private deployment directory"));
    }
    let canonical = match directory.canonicalize() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let metadata = match directory.symlink_metadata() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if !metadata.is_dir()
        || canonical.ancestors().any(|path| path.join(".git").exists())
        || !canonical.join("runtime.dsn").is_file()
    {
        return Err(io::Error::other(
            "Use an existing private Sillok deployment outside version control",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err(io::Error::other(
                "Deployment directory must be private to its owner",
            ));
        }
    }
    Ok(canonical)
}
