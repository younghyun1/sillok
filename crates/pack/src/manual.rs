//! Offline host configuration. Never put a migration login into the environment of the serving process.
use super::{
    credentials::{private, token},
    deploy,
};
use std::{
    env, io,
    net::SocketAddr,
    num::NonZeroU16,
    path::{Component, Path, PathBuf},
};

/// Create a new standalone Sillok deployment using PostgreSQL peer authentication.
#[derive(clap::Parser)]
#[command(name = "sillok-setup", about, version)]
pub struct Setup {
    /// New, absolute private directory outside source control. Never overwritten.
    #[arg(long)]
    directory: PathBuf,
    /// Canonical HTTPS service origin including any nonstandard port.
    #[arg(long)]
    origin: String,
    /// PostgreSQL Unix socket directory. Override with /tmp on hosts using that default.
    #[arg(long, default_value = "/var/run/postgresql")]
    postgres_socket: PathBuf,
    #[arg(long, default_value = "5432")]
    postgres_port: NonZeroU16,
    /// Network address. Defaults to 127.0.0.1:8443 only when no Unix socket is selected.
    #[arg(long)]
    listen: Option<SocketAddr>,
    /// Relay Unix socket. Specify both listeners to serve both.
    #[arg(long)]
    socket: Option<PathBuf>,
    /// Optional dedicated Valkey socket. Generates the account ACL and enables tiered caching.
    #[arg(long)]
    valkey_socket: Option<PathBuf>,
    /// Generate a separate push.secret for endpoint encryption. Provider access stays disabled.
    #[arg(long)]
    prepare_push: bool,
    /// Absolute web asset directory. Defaults to the web directory beside bin.
    #[arg(long)]
    assets: Option<PathBuf>,
}

/// Single-quoted values must round trip through both a shell and systemd. PostgreSQL also interprets backslashes.
fn absolute(path: &Path) -> io::Result<&str> {
    match path.to_str() {
        Some(value)
            if path.is_absolute()
                && !path.components().any(|part| part == Component::ParentDir)
                && !value.contains(['\'', '\\'])
                && !value.chars().any(char::is_control) =>
        {
            Ok(value)
        }
        _ => Err(io::Error::other(
            "Use absolute paths without parent traversal, single quotes, backslashes or control characters",
        )),
    }
}

fn endpoint(path: &Path) -> io::Result<&str> {
    let name = match absolute(path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    #[cfg(unix)]
    if path.file_name().is_none() || std::os::unix::net::SocketAddr::from_pathname(path).is_err() {
        return Err(io::Error::other("Invalid Unix socket path"));
    }
    Ok(name)
}

impl Setup {
    /// Check all input before creating the exclusive private directory.
    pub fn create(self) -> io::Result<()> {
        let origin = match deploy::origin(&self.origin) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if !origin.domain().is_some_and(|host| {
            host.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        }) {
            return Err(io::Error::other("Use a DNS name for the service origin"));
        }
        let assets = match self.assets {
            Some(path) => path,
            None => {
                let executable = match env::current_exe() {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                let Some(root) = executable.parent().and_then(Path::parent) else {
                    return Err(io::Error::other("Supply --assets"));
                };
                root.join("web")
            }
        };
        let web = match absolute(&assets) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let dir = match absolute(&self.directory) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let pg = match absolute(&self.postgres_socket) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut settings = format!(
            "SILLOK_ORIGIN='{}'\nSILLOK_ASSETS='{web}'\nSILLOK_TLS=strict\nSILLOK_DATABASE_TLS=unix\nSILLOK_LOG='sillok=info,warn'\n",
            self.origin
        );
        match self.listen {
            Some(addr) if addr.port() == 0 => {
                return Err(io::Error::other("Choose a nonzero service port"));
            }
            Some(addr) => settings.push_str(&format!("SILLOK_LISTEN={addr}\n")),
            None if self.socket.is_none() => settings.push_str("SILLOK_LISTEN=127.0.0.1:8443\n"),
            None => settings.push_str("SILLOK_LISTEN=off\n"),
        }
        if let Some(path) = self.socket.as_ref() {
            let local = match endpoint(path) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            settings.push_str(&format!("SILLOK_LISTEN_SOCKET='{local}'\n"));
        }
        let mut files = format!(
            "SILLOK_DATABASE_URL_FILE='{dir}/runtime.dsn'\nSILLOK_ACCOUNT_KEY_FILE='{dir}/account.key'\nSILLOK_KEY_FILE='{dir}/relay-key.pem'\nSILLOK_CHAIN_FILE='{dir}/relay-chain.pem'\n"
        );
        if let Some(path) = self.valkey_socket.as_ref() {
            if self.socket.as_ref() == Some(path) {
                return Err(io::Error::other("Choose separate relay and Valkey sockets"));
            }
            let cache = match endpoint(path) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            settings.push_str(&format!(
                "SILLOK_PAGE_STORE=tiered\nSILLOK_VALKEY_SOCKET='{cache}'\n"
            ));
            files.push_str(&format!(
                "SILLOK_VALKEY_PASSWORD_FILE='{dir}/valkey.secret'\n"
            ));
        } else {
            settings.push_str("SILLOK_PAGE_STORE=memory\n");
        }
        let root = &self.directory;
        let account = match token() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match deploy::private_directory(root) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match private(root, ".gitignore", "*\n") {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match private(root, "account.key", &account) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        drop(account);
        if self.prepare_push {
            let push = match token() {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            match private(root, "push.secret", &push) {
                Ok(()) => {}
                Err(error) => return Err(error),
            }
        }
        for role in ["runtime", "migrator"] {
            let dsn = format!(
                "host='{pg}' port={} dbname=sillok user=sillok_{role}\n",
                self.postgres_port
            );
            match private(root, &format!("{role}.dsn"), &dsn) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        if self.valkey_socket.is_some() {
            match deploy::cache_files(root, private) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        match private(root, "relay.conf", &settings) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        private(root, "foreground.env", &files)
    }
}
