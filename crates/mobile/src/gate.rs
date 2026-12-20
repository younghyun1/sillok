//! The lock guards lifecycle changes only. Each command owns a revocable bounded sender.
use crate::error::{Fault, Result};
use sillok::{
    local::api::{Reply, Request},
    storage::path::{remove_if_exists, with_suffix},
    vault::{files, migration, profile::Vault},
};
use sillok_replica::{
    embedded::{Client, Host},
    store::crypto,
};
use sillok_wire::{
    box_key::{Cost, Key},
    local::Kit,
};
use std::{path::PathBuf, sync::Arc};
use tokio::sync::Mutex;
use zeroize::Zeroizing;

#[derive(uniffi::Object)]
pub struct Mobile {
    pub(crate) path: PathBuf,
    pub(crate) host: Mutex<Option<Host>>,
}

#[uniffi::export]
impl Mobile {
    /// Choose the app-private, backup-excluded directory supplied by the platform.
    #[uniffi::constructor]
    pub fn new(directory: String) -> Arc<Self> {
        Arc::new(Self {
            path: PathBuf::from(directory).join("sillok.db"),
            host: Mutex::new(None),
        })
    }

    /// Generate only for explicit setup or recovery, never for already enrolled background launches.
    pub fn new_kit(&self) -> Result<String> {
        let kit = match Kit::generate() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(kit.reveal().to_string())
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl Mobile {
    /// No migration or creation occurs at app startup.
    pub async fn enrolled(&self) -> Result<bool> {
        let path = self.path.clone();
        let present = match crypto(move || Ok(files::enrolled(&path))).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(present)
    }

    /// Both enrollment and recovery require a freshly confirmed offline kit.
    pub async fn unlock(
        &self,
        password: String,
        new_kit: Option<String>,
        recovery: Option<String>,
        remember: bool,
    ) -> Result<Option<Vec<u8>>> {
        let secret = Zeroizing::new(password);
        let fresh = new_kit.map(Zeroizing::new);
        let previous = recovery.map(Zeroizing::new);
        let mut host = self.host.lock().await;
        if host.is_some() {
            return Err(Fault::Conflict);
        }
        let path = self.path.clone();
        let creating = fresh.is_some() && previous.is_none();
        let result = crypto(move || {
            let vault = match (fresh, previous) {
                (None, None) => {
                    // A killed setup already has a confirmed kit. Authenticate its journal
                    // with the original password before activating the staged profile.
                    let pending = match with_suffix(&path, ".upgrade").try_exists() {
                        Ok(value) => value,
                        Err(error) => return Err(error.into()),
                    };
                    if pending {
                        match migration::resume(&path, &secret) {
                            Ok(_) => {}
                            Err(error) => return Err(error),
                        }
                    }
                    match Vault::unlock(&path, &secret) {
                        Ok(value) => value,
                        Err(error) => return Err(error),
                    }
                }
                (Some(value), None) => {
                    let kit = match Kit::parse(&value) {
                        Ok(value) => value,
                        Err(error) => return Err(error.into()),
                    };
                    match migration::enroll(&path, &secret, &kit, false, Cost::PORTABLE) {
                        Ok(_) => {}
                        Err(error) => return Err(error),
                    }
                    match Vault::unlock(&path, &secret) {
                        Ok(value) => value,
                        Err(error) => return Err(error),
                    }
                }
                (Some(value), Some(old)) => {
                    let kit = match Kit::parse(&value) {
                        Ok(value) => value,
                        Err(error) => return Err(error.into()),
                    };
                    let prior = match Kit::parse(&old) {
                        Ok(value) => value,
                        Err(error) => return Err(error.into()),
                    };
                    match Vault::recover(&path, &prior, &secret, &kit) {
                        Ok(value) => value,
                        Err(error) => return Err(error),
                    }
                }
                (None, Some(_)) => return Err(sillok_core::Error::Denied.into()),
            };
            let key = if remember {
                let key = match Key::random() {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                match vault.remember(&key) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                Some(key)
            } else {
                match remove_if_exists(&with_suffix(&path, ".trusted")) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                None
            };
            Ok((vault, key))
        })
        .await;
        let (vault, wrapping) = match result {
            Ok(value) => value,
            Err(sillok_replica::error::Error::Store(error)) if creating => {
                return Err(Fault::enrollment(&error));
            }
            Err(_) => return Err(Fault::Access),
        };
        *host = Some(Host::start(vault, None, false));
        Ok(wrapping.map(|key| key.expose().to_vec()))
    }

    /// A background launch must not open the live stream or implicitly create an account.
    pub async fn restore(&self, key: Vec<u8>, background: bool) -> Result<()> {
        let bytes = Zeroizing::new(key);
        let mut host = self.host.lock().await;
        if host.is_some() {
            return Ok(());
        }
        let path = self.path.clone();
        let wrapping = match Key::read(&bytes) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        drop(bytes);
        let vault = match crypto(move || Vault::trusted(&path, &wrapping)).await {
            Ok(v) => v,
            Err(_) => return Err(Fault::Access),
        };
        *host = Some(Host::start(vault, None, background));
        Ok(())
    }

    /// Invalidate OS re-entry and wait for the active SQLite transaction to finish.
    pub async fn seal(&self) -> Result<()> {
        let mut host = self.host.lock().await;
        if let Some(active) = host.take() {
            let cancelled = active.client().store.call(|vault| vault.cancel_all()).await;
            match active.close().await {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            if cancelled.is_err() {
                tracing::warn!("Platform must clear all alarm handles on lock");
            }
        }
        let path = with_suffix(&self.path, ".trusted");
        match crypto(move || remove_if_exists(&path)).await {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    /// A cancelled future drops its watch subscription. No callbacks are retained by Rust.
    pub async fn changed(&self, generation: i64) -> Result<i64> {
        let client = match self.client().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let current = match client.changed(generation).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(current)
    }
}

impl Mobile {
    /// Never hold a lifecycle guard across an ordinary read, write or network request.
    pub(crate) async fn client(&self) -> Result<Client> {
        match self.host.lock().await.as_ref() {
            Some(host) => Ok(host.client()),
            None => Err(Fault::Locked),
        }
    }

    pub(crate) async fn request(&self, request: Request) -> Result<Reply> {
        let client = match self.client().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let reply = match client.request(request).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Fault::reply(reply)
    }

    pub(crate) async fn write(&self, request: Request) -> Result<()> {
        match self.request(request).await {
            Ok(Reply::Changed(_) | Reply::Ok | Reply::Archive(_)) => Ok(()),
            Err(e) => Err(e),
            _ => Err(Fault::Failed),
        }
    }
}
