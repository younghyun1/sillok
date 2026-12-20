//! Prepare a new private directory for one relay and its local account store.
//! No account is created, and no key is written inside the source tree.

use super::credentials::{existing, token, wal_key, write};
use std::{fs, io, path::Path};
use url::Url;
use zeroize::Zeroizing;

/// Accept an HTTPS origin only. The DNS name determines passkey relying-party scope.
pub(crate) fn origin(input: &str) -> io::Result<Url> {
    match Url::parse(input) {
        Ok(url)
            if url.scheme() == "https"
                && url.origin().ascii_serialization() == input
                && url.domain().is_some()
                && url.port() != Some(0) =>
        {
            Ok(url)
        }
        _ => Err(io::Error::other(
            "Use a canonical HTTPS origin with a DNS host and no trailing slash",
        )),
    }
}

/// Pair the password used by PostgreSQL setup with a socket-only client credential.
fn role_files(dir: &Path, role: &str) -> io::Result<()> {
    let secret = match token() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match write(dir, &format!("{role}.secret"), &secret) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let dsn = Zeroizing::new(format!(
        "host=/var/run/postgresql dbname=sillok user=sillok_{role} password={}",
        secret.as_str()
    ));
    match write(dir, &format!("{role}.dsn"), &dsn) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(())
}

/// Provision per-role random credentials and a dedicated socket. Never place DSNs in arguments.
fn database(dir: &Path) -> io::Result<()> {
    let admin = match token() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match write(dir, "database.secret", &admin) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match write(dir, ".gitignore", "*\n") {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    for role in ["runtime", "migrator"] {
        match role_files(dir, role) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Refuse existing paths and version-controlled parents for all provisioning commands.
pub(crate) fn private_directory(directory: &Path) -> io::Result<&str> {
    if !cfg!(unix) {
        return Err(io::Error::other(
            "Use a Unix host for private deployment files",
        ));
    }
    let parent = match directory.parent() {
        Some(value) if directory.is_absolute() => value,
        _ => {
            return Err(io::Error::other(
                "Specify an absolute path to a new private directory",
            ));
        }
    };
    let parent = match parent.canonicalize() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if parent.ancestors().any(|p| p.join(".git").exists()) {
        return Err(io::Error::other(
            "Store credentials outside version control",
        ));
    }
    let path = match directory.to_str() {
        Some(value) if !value.contains(['\n', '\r', '\'']) => value,
        _ => {
            return Err(io::Error::other(
                "Use a deployment directory without quotes or newlines",
            ));
        }
    };
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(directory) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(path)
}

/// Issue only the temporary credential. Normal Compose deployments never mount it.
pub fn recovery(directory: &Path) -> io::Result<()> {
    let path = match private_directory(directory) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match write(directory, ".gitignore", "*\n") {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match role_files(directory, "recovery") {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    // Give each restore its own data and socket volumes, even on the same Docker host.
    let mut id = [0u8; 8];
    if getrandom::fill(&mut id).is_err() {
        return Err(io::Error::other("Secure random generator unavailable"));
    }
    let project = data_encoding::HEXLOWER.encode(&id);
    write(
        directory,
        "recovery.env",
        &format!(
            "SILLOK_RECOVERY_SECRETS='{path}'\nSILLOK_RECOVERY_PROJECT=sillok-restore-{project}\n"
        ),
    )
}

/// Provision a relay once. Never replace credentials of a running installation.
pub fn create(directory: &Path, app: &str) -> io::Result<()> {
    match origin(app) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let path = match private_directory(directory) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match database(directory) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match valkey(directory) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let account_key = match token() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match write(directory, "account.key", &account_key) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let push = match token() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match write(directory, "push.secret", &push) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    write(
        directory,
        "compose.env",
        &format!("SILLOK_SECRETS='{path}'\nSILLOK_ORIGIN={app}\n"),
    )
}

/// Add a page-cache credential to a private deployment. Existing roles are never overwritten.
/// The server sees only a password digest and may serve two operations on the dedicated key prefix.
pub fn valkey(directory: &Path) -> io::Result<()> {
    cache_files(directory, write)
}

/// The native service and Compose use different local file permissions for the same ACL.
pub(crate) fn cache_files(
    directory: &Path,
    output: fn(&Path, &str, &str) -> io::Result<()>,
) -> io::Result<()> {
    use sha2::{Digest, Sha256};
    let canonical = match existing(directory) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    for filename in ["valkey.secret", "valkey.acl"] {
        let exists = match canonical.join(filename).try_exists() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if exists {
            return Err(io::Error::other("Valkey credentials already exist"));
        }
    }
    let password = match token() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let digest = Sha256::digest(password.as_bytes());
    let hashed = data_encoding::HEXLOWER.encode(&digest);
    let acl = format!(
        "user default off\nuser sillok reset on #{hashed} ~sillok:pages:v1:* -@all +getrange +set\n"
    );
    match output(&canonical, "valkey.secret", &password) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    output(&canonical, "valkey.acl", &acl)
}

/// Add one independent WAL encryption key without replacing any earlier backup credentials.
pub fn wal(directory: &Path) -> io::Result<()> {
    let canonical = match existing(directory) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let secret = match wal_key() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    write(&canonical, "wal.key", &secret)
}
