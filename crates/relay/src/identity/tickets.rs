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
