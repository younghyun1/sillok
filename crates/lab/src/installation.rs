//! Synthetic, encrypted replicas using the same embedded owner and network loop as mobile.

use crate::{Result, auth, server::Lab};
use sillok::{
    error::SillokError,
    local::{
        api::Reply,
        network::{Control, Response},
    },
    vault::{migration, profile::Vault},
};
use sillok_replica::embedded::{Client, Host};
use sillok_wire::{account::Session, box_key::Cost, directory::Address, local::Kit};
use std::time::Duration;
use uuid::Uuid;

pub(crate) const PASSPHRASE: &str = "Only synthetic test rows in this local cluster";

pub struct Installation {
    pub host: Host,
    pub client: Client,
    pub address: Address,
    pub fingerprint: String,
    pub access: Session,
    pub factor: crate::login::Factor,
}

impl Installation {
    /// A password, archive secrets, actor and signing identity are generated independently of the service.
    pub async fn new(lab: &Lab, subject: &str, code: String, quic: bool) -> Result<Self> {
        Self::with_history(lab, subject, code, quic, 0).await
    }

    /// Migrate synthetic 1.x records before pairing. These events retain their original canonical bytes.
    pub async fn with_history(
        lab: &Lab,
        subject: &str,
        code: String,
        quic: bool,
        records: u32,
    ) -> Result<Self> {
        let path = lab.cluster.path().join(format!("{subject}.db"));
        let created = tokio::task::spawn_blocking(move || -> Result<_> {
            let kit = match Kit::generate() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if records != 0 {
                match crate::legacy::populate(&path, records, jiff::Timestamp::now()) {
                    Ok(()) => {}
                    Err(error) => return Err(error),
                }
            }
            match migration::enroll(&path, PASSPHRASE, &kit, records != 0, Cost::PORTABLE) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            let vault = match Vault::unlock(&path, PASSPHRASE) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let device = match vault.worker_device() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            Ok((vault, device))
        })
        .await;
        let created = match created {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let (mut vault, signer) = match created {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let address = Address {
            account: vault.account(),
            device: signer.id,
        };
        let fingerprint = match signer.identity().fingerprint() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let (access, factor) = match auth::login(
            &lab.relay,
            &lab.pem,
            subject,
            address.account,
            &signer,
            code,
        )
        .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        drop(signer);
        let origin = lab.relay.origin.as_str().to_owned();
        let initialized = tokio::task::spawn_blocking(move || -> Result<_> {
            match vault.save_session(&origin, true, &access) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            match vault.set_quic(quic) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            Ok((vault, access))
        })
        .await;
        let initialized = match initialized {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let (vault, access) = match initialized {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let host = Host::start(vault, Some(lab.pem.as_bytes().to_vec()), false);
        let client = host.client();
        let result = Self {
            host,
            client,
            address,
            fingerprint,
            factor,
            access,
        };
        match result
            .until("connect", |v| match v.connections() {
                Ok(c) => Ok(c.online),
                Err(e) => Err(e),
            })
            .await
        {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(result)
    }

    /// A watch receiver avoids re-querying the database during network waits.
    pub async fn until(
        &self,
        step: &'static str,
        ready: impl Fn(&mut Vault) -> std::result::Result<bool, SillokError> + Copy + Send + 'static,
    ) -> Result<()> {
        self.until_for(step, Duration::from_secs(20), ready).await
    }

    /// A large first upload needs a longer deadline than a single control request.
    pub async fn until_for(
        &self,
        step: &'static str,
        deadline: Duration,
        ready: impl Fn(&mut Vault) -> std::result::Result<bool, SillokError> + Copy + Send + 'static,
    ) -> Result<()> {
        let wait = async {
            let mut generation = -1;
            loop {
                let seen = match self.client.changed(generation).await {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                generation = seen;
                let done = match self.client.store.call(ready).await {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                if done {
                    return Ok::<(), anyhow::Error>(());
                }
            }
        };
        match tokio::time::timeout(deadline, wait).await {
            Ok(result) => result,
            Err(_) => {
                let c = match self.client.store.call(|v| v.connections()).await {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                let problem = c
                    .error
                    .or_else(|| c.archives.into_iter().find_map(|a| a.error));
                Err(anyhow::anyhow!(
                    "timeout during {step}, service error {problem:?}"
                ))
            }
        }
    }

    /// Ensure both upload receipt and verified local cursor reached the same epoch.
    pub async fn caught_up(&self, id: Uuid, epoch: i64, position: i64) -> Result<()> {
        self.until("cursor application", move |v| {
            let info = match v.connections() {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            Ok(info.archives.iter().any(|d| {
                d.scope.archive == id
                    && d.scope.epoch == epoch
                    && d.queued == 0
                    && d.acknowledged >= position
                    && d.service.is_some_and(|c| c.position >= position)
            }))
        })
        .await
    }

    pub async fn control(&self, action: Control) -> Result<Response> {
        let reply = match self.client.network(action).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match reply {
            Reply::Network(response) => Ok(response),
            Reply::Failure { code, message, .. } => Err(anyhow::anyhow!(
                "network operation {code} failed, {message}"
            )),
            _ => Err(anyhow::anyhow!("unexpected network response")),
        }
    }
}
