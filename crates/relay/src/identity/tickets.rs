//! Capped, short-lived server-side state. Only a random handle crosses the browser boundary.
use super::{
    credential::{CodeSet, Factor, Grant, Identity, Pairing, Secret},
    secrets::Name,
};
use crate::error::{Error, Result};
use jiff::Timestamp;
use sillok_wire::authorization::{Start, secret, valid};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;
use webauthn_rs::prelude::{DiscoverableAuthentication, PasskeyRegistration};

pub enum Purpose {
    Enroll(Start),
    Settings,
    Reset,
}

pub struct Editor {
    pub user: Identity,
    pub name: Name,
    pub purpose: Purpose,
    pub strong: Timestamp,
}

pub enum Destination {
    Login(Start),
    Settings(Name),
}

pub enum Ticket {
    Manage(Editor),
    Password(Editor, Pairing),
    Register(Editor, Box<PasskeyRegistration>),
    Login(Destination, Box<DiscoverableAuthentication>),
    Codes(Editor, Option<Factor>, CodeSet),
    Exchange { state: [u8; 32], grant: Grant },
}

struct Slot {
    expires: Instant,
    value: Box<Ticket>,
}

#[derive(Default)]
pub struct Tickets {
    inner: Mutex<HashMap<[u8; 32], Slot>>,
}

impl Tickets {
    /// There is no serialized client-side credential state. A process restart invalidates in-flight work.
    pub async fn issue(&self, value: Ticket) -> Result<Secret> {
        let ttl = match &value {
            Ticket::Exchange { .. } => 60,
            Ticket::Register(..) | Ticket::Login(..) => 120,
            _ => 300,
        };
        let key = match secret() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let digest = *blake3::hash(key.as_bytes()).as_bytes();
        let mut inner = self.inner.lock().await;
        let now = Instant::now();
        if inner.len() >= 512 {
            inner.retain(|_, v| v.expires > now);
        }
        if inner.len() >= 512 || inner.contains_key(&digest) {
            return Err(Error::Busy);
        }
        inner.insert(
            digest,
            Slot {
                expires: now + Duration::from_secs(ttl),
                value: Box::new(value),
            },
        );
        Ok(Secret(key))
    }

    /// Removing under the lock makes two simultaneous submissions mutually exclusive.
    pub async fn take(&self, token: &str) -> Result<Ticket> {
        if !valid(token) {
            return Err(Error::Unauthorized);
        }
        let digest = blake3::hash(token.as_bytes());
        let slot = self.inner.lock().await.remove(digest.as_bytes());
        match slot {
            Some(slot) if slot.expires > Instant::now() => Ok(*slot.value),
            _ => Err(Error::Unauthorized),
        }
    }

    /// Reuse the relay maintenance tick. Expiry is always checked on use.
    pub async fn prune(&self) {
        let now = Instant::now();
        self.inner.lock().await.retain(|_, v| v.expires > now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::gate::Gate;

    /// Generate a settings ticket without providing any login grant.
    fn pending() -> Result<Ticket> {
        let name = match Gate::name("synthetic".to_owned()) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Ticket::Manage(Editor {
            name,
            user: Identity {
                handle: uuid::Uuid::now_v7(),
                subject: [1; 32],
                version: 1,
            },
            strong: Timestamp::now(),
            purpose: Purpose::Settings,
        }))
    }

    #[tokio::test]
    async fn simultaneous_claims_cannot_both_succeed() -> Result<()> {
        let tickets = Tickets::default();
        let value = match pending() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let handle = match tickets.issue(value).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let (a, b) = tokio::join!(tickets.take(&handle.0), tickets.take(&handle.0));
        assert_ne!(a.is_ok(), b.is_ok());
        assert!(matches!(
            tickets.take(&handle.0).await,
            Err(Error::Unauthorized)
        ));
        Ok(())
    }

    #[tokio::test]
    async fn expiry_is_enforced_without_a_maintenance_tick() -> Result<()> {
        let tickets = Tickets::default();
        let value = match pending() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let handle = match tickets.issue(value).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        for item in tickets.inner.lock().await.values_mut() {
            item.expires = Instant::now();
        }
        assert!(matches!(
            tickets.take(&handle.0).await,
            Err(Error::Unauthorized)
        ));
        for _ in 0..512 {
            let next = match pending() {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            match tickets.issue(next).await {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        let value = match pending() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert!(matches!(tickets.issue(value).await, Err(Error::Busy)));
        for item in tickets.inner.lock().await.values_mut() {
            item.expires = Instant::now();
        }
        tickets.prune().await;
        assert!(tickets.inner.lock().await.is_empty());
        Ok(())
    }
}
