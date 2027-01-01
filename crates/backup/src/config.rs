//! The publisher holds two signing seeds and a keyed deduplication index, never a recovery identity.
use crate::{
    error::{Error, Result},
    files,
    options::{Init, Source, Ssh, destination},
};
use data_encoding::BASE64URL_NOPAD;
use serde::{Deserialize, Serialize};
use sillok_git::process::Repo;
use sillok_wire::{
    backup::{Signer, Verifier, valid_recipient},
    box_key::Key,
};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use zeroize::Zeroizing;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub remote: String,
    pub ssh: Ssh,
    pub recipient: String,
    pub escrow: String,
    pub source: Source,
}

pub struct Publisher {
    pub config: Settings,
    pub signer: Signer,
    pub index: Key,
    pub pin: Verifier,
}

/// Hold no credentials in the process command line. Source files use the same encoding as the relay.
pub fn secret(path: &Path) -> Result<Zeroizing<Vec<u8>>> {
    let mut value = match files::read(path, true) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    while matches!(value.last(), Some(b'\r' | b'\n')) {
        value.pop();
    }
    let mut bytes = Zeroizing::new([0; 32]);
    if value.len() != 43 || BASE64URL_NOPAD.decode_mut(&value, &mut *bytes).is_err() {
        return Err(Error::Config);
    }
    Ok(value)
}

/// Parse text only. Settings validates both hybrid identities before the first write.
fn recipient(path: &Path) -> Result<String> {
    let raw = match files::read(path, false) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match std::str::from_utf8(&raw) {
        Ok(text) => Ok(text.trim().to_owned()),
        _ => Err(Error::Recipient),
    }
}

impl Ssh {
    /// Keep OpenSSH's percent substitutions and host-file list separators out of deployment paths.
    pub fn validate(&self) -> Result<()> {
        match (&self.ssh_key, &self.known_hosts) {
            (None, None) => Ok(()),
            (Some(key), Some(hosts)) => {
                for path in [key, hosts] {
                    if !path.is_absolute()
                        || !path
                            .as_os_str()
                            .as_encoded_bytes()
                            .iter()
                            .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(b))
                    {
                        return Err(Error::Destination);
                    }
                }
                if !hosts.is_file() {
                    return Err(Error::Destination);
                }
                files::check(key, false)
            }
            _ => Err(Error::Destination),
        }
    }

    /// The Git subprocess has no hook, working tree, interactive prompt or global Git configuration.
    pub async fn repository(&self, dir: PathBuf) -> Result<Repo> {
        let mut repo = match Repo::create(&dir).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        repo.deadline(Duration::from_secs(360));
        if let (Some(key), Some(hosts)) = (&self.ssh_key, &self.known_hosts) {
            repo.deploy_key(key.to_owned(), hosts.to_owned());
        }
        Ok(repo)
    }
}

impl Settings {
    /// Check editable deployment paths and URL policy on every invocation.
    fn validate(&self) -> Result<()> {
        if self
            .branch
            .as_deref()
            .is_some_and(|name| !sillok_git::process::valid_branch(name))
            || !valid_recipient(&self.recipient)
            || !valid_recipient(&self.escrow)
            || self.recipient == self.escrow
        {
            return Err(Error::Recipient);
        }
        if !matches!(destination(&self.remote), Ok(value) if value == self.remote) {
            return Err(Error::Destination);
        }
        let pg = &self.source.postgres_socket;
        if !pg.is_absolute()
            || !pg
                .to_str()
                .is_some_and(|s| !s.contains(',') && !s.chars().any(char::is_control))
        {
            return Err(Error::Config);
        }
        if let Some(path) = &self.source.pgpass {
            match files::check(path, false) {
                Ok(()) => {}
                Err(error) => return Err(error),
            }
        }
        let account = match secret(&self.source.account_key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if let Some(path) = &self.source.push_key {
            match secret(path) {
                Ok(value) if value == account => return Err(Error::Config),
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        self.ssh.validate()
    }
}

impl Init {
    /// Never reuse a signing identity, install a scheduler or touch the remote during setup.
    pub fn create(self, branch: Option<String>) -> Result<()> {
        let remote = match self.destination() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let (recipient, escrow) = match (
            recipient(&self.recipient),
            recipient(&self.escrow_recipient),
        ) {
            (Ok(a), Ok(b)) => (a, b),
            _ => return Err(Error::Recipient),
        };
        let settings = Settings {
            branch,
            remote,
            ssh: self.ssh,
            recipient,
            escrow,
            source: self.source,
        };
        match settings.validate() {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        let mut key = Zeroizing::new([0_u8; 96]);
        if getrandom::fill(key.as_mut()).is_err() {
            return Err(Error::Config);
        }
        let pin = match Signer::read(&key[..64]).and_then(|v| v.verifier()) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let (config, public) = match (
            serde_json::to_vec_pretty(&settings),
            serde_json::to_vec(&pin),
        ) {
            (Ok(a), Ok(b)) => (a, b),
            _ => return Err(Error::Config),
        };
        let dir = self.config;
        match files::directory(&dir, false) {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        for (name, data) in [
            (".gitignore", b"*\n".as_slice()),
            ("config.json", &config),
            ("signing.key", &*key),
            ("backup.pub", &public),
        ] {
            match files::new_file(&dir.join(name), data) {
                Ok(()) => {}
                Err(error) => return Err(error),
            }
        }
        files::sync(&dir)
    }
}

impl Publisher {
    /// Load the same signing key and independent public pin across restarts.
    pub fn load(dir: &Path) -> Result<Self> {
        match files::check(dir, true) {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        let config: Settings = match files::json(&dir.join("config.json"), true) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match config.validate() {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        let key = match files::read(&dir.join("signing.key"), true) {
            Ok(value) if value.len() == 96 => value,
            _ => return Err(Error::Config),
        };
        let pin = match files::json(&dir.join("backup.pub"), false) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let signer = match Signer::read(&key[..64]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let index = match Key::read(&key[64..]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
            config,
            signer,
            index,
            pin,
        })
    }
}
