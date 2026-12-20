//! Prepare a new private directory for one relay and its local account store.
//! No account is created, and no key is written inside the source tree.

use data_encoding::BASE64URL_NOPAD;
use std::{
    fs,
    io::{self, Write},
    path::Path,
};
use url::Url;
use zeroize::Zeroizing;

/// Accept an HTTPS origin only. Exact host names also determine passkey relying-party scope.
fn origin(input: &str) -> io::Result<Url> {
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

/// Each role receives an independent 256-bit random secret.
fn token() -> io::Result<Zeroizing<String>> {
    let mut key = Zeroizing::new([0; 32]);
    if getrandom::fill(key.as_mut()).is_err() {
        return Err(io::Error::other("Secure random generator unavailable"));
    }
    Ok(Zeroizing::new(BASE64URL_NOPAD.encode(key.as_ref())))
}

/// Each Compose service mounts individual files as different users. Only the owner may traverse the directory.
fn write(dir: &Path, name: &str, value: &str) -> io::Result<()> {
    let path = dir.join(name);
    let mut file = match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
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
        match file.set_permissions(fs::Permissions::from_mode(0o444)) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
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
fn private_directory(directory: &Path) -> io::Result<&str> {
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
        _ => return Err(io::Error::other("Directory is unsuitable for Compose")),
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
pub(crate) fn recovery(directory: &Path) -> io::Result<()> {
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
pub(crate) fn create(directory: &Path, app: &str) -> io::Result<()> {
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
pub(crate) fn valkey(directory: &Path) -> io::Result<()> {
    use sha2::{Digest, Sha256};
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
    match write(&canonical, "valkey.secret", &password) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    write(&canonical, "valkey.acl", &acl)
}
