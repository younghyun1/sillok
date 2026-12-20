//! Short-lived service sessions and explicitly approved browser sign-in.

use crate::{
    error::{Error, Result},
    store::{self, Store},
};
use jiff::Timestamp;
use sillok::vault::replica::account::Credentials;
use sillok_link::{
    client::{Relay, User},
    live::Transport,
    origin::Origin,
    route::Route,
    tls::Mode,
};
use sillok_wire::{
    account::Session,
    authorization::{Pending, Renew},
    device::Device,
};
use std::{pin::Pin, sync::Arc, time::Duration};
use tokio::time::Instant;
use uuid::Uuid;
use zeroize::Zeroizing;

pub(crate) type Login = Pin<Box<dyn Future<Output = Result<()>> + Send>>;

pub(crate) struct Active {
    pub store: Store,
    pub actor: Uuid,
    pub signer: Arc<Device>,
    pub mode: Transport,
    pub relay: Relay,
    session: Session,
    strict: bool,
}

impl Active {
    /// One authenticated HTTP pool is reused until lock, sign-out or an explicit policy change.
    pub async fn load(store: Store, ca: Option<&[u8]>, route: &Route) -> Result<Option<Active>> {
        let credentials = match store.call(|vault| vault.credentials()).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Some(Credentials {
            origin,
            strict,
            quic,
            session,
        }) = credentials
        else {
            return Ok(None);
        };
        let origin = match Origin::parse(&origin) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let relay = match Relay::via(origin, policy(strict), ca, route) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let device = match store.call(|vault| vault.worker_device()).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let actor = session.account;
        let mode = if quic && !route.is_local() {
            Transport::Quic
        } else {
            Transport::Sse
        };
        Ok(Some(Self {
            store,
            actor,
            signer: Arc::new(device),
            mode,
            relay,
            session,
            strict,
        }))
    }

    pub fn user(&self) -> User<'_> {
        self.relay.user(&self.session)
    }

    /// Renew shortly before expiry, not on an interval. Session tokens are single use.
    pub fn renewal(&self) -> Instant {
        let remaining = self
            .session
            .expires
            .as_millisecond()
            .saturating_sub(Timestamp::now().as_millisecond())
            .saturating_sub(35_000)
            .clamp(0, 86_400_000);
        Instant::now() + Duration::from_millis(remaining as u64)
    }

    pub async fn refresh(&mut self) -> Result<()> {
        let device = self.signer.clone();
        let secret = Zeroizing::new(self.session.refresh.clone());
        let proof = store::crypto(move || {
            let proof = match Renew::create(&device, &secret) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            Ok(proof)
        })
        .await;
        let proof = match proof {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let session = match self.relay.renew(&proof).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if session.account != self.actor || session.device != self.signer.id {
            return Err(Error::Integrity);
        }
        let origin = self.relay.origin.as_str().to_owned();
        let strict = self.strict;
        let saved = self
            .store
            .call(move |vault| {
                match vault.save_session(&origin, strict, &session) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                Ok(session)
            })
            .await;
        let latest = match saved {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        self.session = latest;
        Ok(())
    }
}

fn policy(strict: bool) -> Mode {
    if strict {
        Mode::Strict
    } else {
        Mode::Compatible
    }
}

/// Opening the URL is a user-interface responsibility. The verifier and listener stay in this worker.
pub(crate) async fn begin(
    store: Store,
    raw: String,
    strict: bool,
    invite: Option<String>,
    ca: Option<&[u8]>,
    route: &Route,
    redirect: Option<tokio::sync::oneshot::Receiver<String>>,
) -> Result<(String, Login)> {
    let origin = match Origin::parse(&raw) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let name = origin.as_str().to_owned();
    match store.call(move |v| v.check_origin(&name, strict)).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let relay = match Relay::via(origin, policy(strict), ca, route) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let pending = match Pending::new() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (callback, mut start) = match crate::callback::Callback::new(&pending, redirect).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match start.enroll(invite.as_deref()) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let url = match relay.begin(&start).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let approved = relay.origin.as_str().to_owned();
    match store
        .call(move |vault| vault.signing_in(&approved, strict))
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let invite = invite.map(Zeroizing::new);
    let future = Box::pin(async move {
        let mut code = match callback.receive(&pending.state).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let token = invite.map(|mut token| std::mem::take(&mut *token));
        let source = store
            .call(|vault| {
                let signer = match vault.worker_device() {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok((vault.account(), signer))
            })
            .await;
        let (account, device) = match source {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let exchange = store::crypto(move || {
            let exchange = match pending.finish(
                std::mem::take(&mut *code),
                &start.state,
                &device,
                account,
                token,
            ) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            Ok(exchange)
        })
        .await;
        let exchange = match exchange {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let session = match relay.exchange(&exchange).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        store
            .call(move |vault| vault.save_session(relay.origin.as_str(), strict, &session))
            .await
    });
    Ok((url, future))
}
