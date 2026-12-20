//! Isolate external provider failures from the durable sync path.

use super::{apple::Apple, browser::Browser, firebase::Firebase};
use crate::{
    error::{Error, Result},
    repository::{
        push::{Destination, Endpoints},
        session::Principal,
    },
    service::config::{mode, secret},
};
use data_encoding::BASE64URL_NOPAD;
use futures_util::{StreamExt, stream};
use reqwest::{Client, RequestBuilder};
use sillok_link::tls;
use sillok_wire::{
    box_key::Key,
    push::{Capabilities, Registration, Service},
};
use std::{env, sync::Arc, time::Duration};
use tokio::sync::mpsc;
use uuid::Uuid;
use zeroize::Zeroizing;

pub struct Providers {
    http: Client,
    key: Arc<Key>,
    apple: Option<Apple>,
    firebase: Option<Firebase>,
    browser: Option<Browser>,
}

/// A cold server with no provider credentials has no queue, key or network runtime for push.
pub struct Bridge {
    pub key: Arc<Key>,
    pub capabilities: Capabilities,
    jobs: mpsc::Sender<(Principal, Uuid)>,
}

impl Bridge {
    /// A missed hint is repaired by ordinary cursor reconciliation on the next foreground.
    pub fn invalidate(&self, actor: Principal, stream: Uuid) {
        if self.jobs.try_send((actor, stream)).is_err() {
            tracing::warn!("Background hint queue unavailable");
        }
    }

    /// Validate the token before writing the encrypted capability and again before delivery.
    pub fn accepts(&self, registration: &Registration) -> bool {
        registration.valid()
            && match registration.service {
                Service::Apns => self.capabilities.apns,
                Service::Fcm => self.capabilities.fcm,
                Service::Browser => {
                    self.capabilities.web.is_some()
                        && super::browser::endpoint(&registration.token).is_ok()
                }
            }
    }
}

impl Providers {
    /// Fail closed on partial deployments. A server key never doubles as a content key.
    pub fn load() -> Result<Option<Self>> {
        let apple = match Apple::load() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let firebase = match Firebase::load() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let browser = match Browser::load() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if apple.is_none() && firebase.is_none() && browser.is_none() {
            if env::var_os("SILLOK_PUSH_KEY_FILE").is_some() {
                return Err(Error::Config);
            }
            return Ok(None);
        }
        if jsonwebtoken::crypto::CryptoProvider::try_get_default().is_none() {
            return Err(Error::Config);
        }
        let raw = match secret("SILLOK_PUSH_KEY_FILE") {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let bytes = match BASE64URL_NOPAD.decode(raw.as_bytes()) {
            Ok(v) => Zeroizing::new(v),
            Err(_) => return Err(Error::Config),
        };
        let key = match Key::read(&bytes) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let policy = match mode("SILLOK_PUSH_TLS") {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let http = match tls::http(policy, None) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        tracing::info!(mode=?policy,apns=apple.is_some(),fcm=firebase.is_some(),web=browser.is_some(),"Optional background signals enabled");
        Ok(Some(Self {
            http,
            key: Arc::new(key),
            apple,
            firebase,
            browser,
        }))
    }

    /// At most 256 pending invalidations and four concurrent short-lived provider requests.
    pub(crate) fn start(mut self, store: impl Endpoints) -> Bridge {
        let capabilities = Capabilities {
            apns: self.apple.is_some(),
            fcm: self.firebase.is_some(),
            web: self.browser.as_ref().map(|w| w.public.clone()),
        };
        let (jobs, mut receiver) = mpsc::channel(256);
        let bridge = Bridge {
            key: self.key.clone(),
            capabilities,
            jobs,
        };
        tokio::spawn(async move {
            while let Some((actor, id)) = receiver.recv().await {
                if let Err(error) = self.batch(&store, actor, id).await {
                    tracing::warn!(code = error.response().1, "Background signal unavailable");
                }
            }
        });
        bridge
    }

    /// Release the database connection before any third-party communication.
    async fn batch(&mut self, store: &impl Endpoints, actor: Principal, id: Uuid) -> Result<()> {
        let targets = match store.claim(actor, id).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut requests = Vec::with_capacity(targets.len());
        for target in targets {
            let registration = match target.open(&self.key) {
                Ok(r) if r.valid() => r,
                _ => {
                    tracing::warn!("Rejected unreadable push registration");
                    continue;
                }
            };
            match self.request(&registration).await {
                Ok(request) => requests.push(request),
                Err(error) => {
                    tracing::warn!(code=error.response().1,provider=?registration.service,"Cannot prepare wake signal")
                }
            }
        }
        stream::iter(requests).for_each_concurrent(4, deliver).await;
        Ok(())
    }

    /// Providers see a routing credential and a constant signal, never a stream identifier.
    async fn request(&mut self, target: &Registration) -> Result<RequestBuilder> {
        match target.service {
            Service::Apns => {
                if let Some(sender) = &mut self.apple {
                    return sender.request(&self.http, &target.token).await;
                }
            }
            Service::Fcm => {
                if let Some(sender) = &mut self.firebase {
                    return sender.request(&self.http, &target.token).await;
                }
            }
            Service::Browser => {
                if let Some(sender) = &self.browser {
                    return sender.request(&self.http, &target.token).await;
                }
            }
        }
        Err(Error::Unavailable)
    }
}

/// Response bodies and URLs can contain secrets. Record only provider status.
async fn deliver(request: RequestBuilder) {
    match request.timeout(Duration::from_secs(8)).send().await {
        Ok(response) if response.status().is_success() => {}
        Ok(response) => tracing::warn!(status = response.status().as_u16(), "Wake signal declined"),
        Err(_) => tracing::warn!("Wake provider unreachable"),
    }
}
