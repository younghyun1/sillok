//! Native service client. Every request goes to a fixed origin with redirects disabled.

use crate::{
    Error, Result, io,
    origin::Origin,
    tls::{self, Mode},
};
use reqwest::{Client, RequestBuilder};
use serde::{Serialize, de::DeserializeOwned};
use sillok_wire::{
    OBJECT_LIMIT, PAGE_LIMIT,
    account::Session,
    authorization::{Exchange, Renew, Start},
    directory::{Accept, Address, Admission, Contact, Head, ReceiptState},
    membership::{Rotation, SNAPSHOT_LIMIT, Signed},
    protocol::Cursor,
    transfer::{Accepted, Delivery, Range, Upload},
};
use std::error::Error as _;
use uuid::Uuid;

/// Reuse connections within a single authenticated origin and policy only.
#[derive(Clone)]
pub struct Relay {
    pub origin: Origin,
    pub(crate) http: Client,
    #[cfg(feature = "quic")]
    pub(crate) tls: std::sync::Arc<rustls::ClientConfig>,
}

impl Relay {
    /// Allocate transport state only for profiles with a configured service.
    pub fn new(origin: Origin, mode: Mode, ca: Option<&[u8]>) -> Result<Self> {
        let http = match tls::multiplexed(mode, ca) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        #[cfg(feature = "quic")]
        let tls = match tls::client(mode, ca) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self {
            origin,
            http,
            #[cfg(feature = "quic")]
            tls: std::sync::Arc::new(tls),
        })
    }

    /// Make a browser sign-in URL. Reject URL schemes which might activate another local program.
    pub async fn begin(&self, start: &Start) -> Result<String> {
        match start.validate() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let request = self.http.post(self.origin.api("auth/begin")).json(start);
        let raw: String = match send(request, 16384).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let url = match url::Url::parse(&raw) {
            Ok(value) => value,
            Err(_) => return Err(Error::Origin),
        };
        if url.scheme() != "https"
            || url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return Err(Error::Origin);
        }
        Ok(raw)
    }

    /// The refresh secret is persisted only in encrypted local storage.
    pub async fn exchange(&self, exchange: &Exchange) -> Result<Session> {
        let request = self
            .http
            .post(self.origin.api("auth/exchange"))
            .json(exchange);
        let result: Session = match send(request, 4096).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if result.device != exchange.device.device {
            return Err(Error::Integrity);
        }
        Ok(result)
    }

    /// Rotating a token is never retried implicitly.
    pub async fn renew(&self, renew: &Renew) -> Result<Session> {
        let request = self.http.post(self.origin.api("auth/refresh")).json(renew);
        let result: Session = match send(request, 4096).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if result.device != renew.device {
            return Err(Error::Integrity);
        }
        Ok(result)
    }

    /// Borrow an authenticated session. The client cannot accidentally keep it past Lock Vault.
    pub fn user<'a>(&'a self, session: &'a Session) -> User<'a> {
        User {
            relay: self,
            session,
        }
    }
}

pub struct User<'a> {
    pub(crate) relay: &'a Relay,
    pub(crate) session: &'a Session,
}

impl User<'_> {
    /// Session credentials are always headers, never query parameters.
    pub(crate) fn get(&self, route: &str) -> RequestBuilder {
        self.relay
            .http
            .get(self.relay.origin.api(route))
            .bearer_auth(&self.session.access)
    }
    pub(crate) fn post(&self, route: &str, body: &impl Serialize) -> RequestBuilder {
        self.relay
            .http
            .post(self.relay.origin.api(route))
            .bearer_auth(&self.session.access)
            .json(body)
    }

    /// Retrieve compact authorized heads, including pending invitations.
    pub async fn heads(&self) -> Result<Vec<Head>> {
        send(self.get("streams"), 256 * 1024).await
    }

    /// First publish binds the owner identity and the public genesis checkpoint.
    pub async fn publish(&self, doc: &Signed) -> Result<()> {
        send(self.post("streams", doc), 256).await
    }

    /// Submit only envelopes already persisted in the vault. A large route accepts exactly one.
    pub async fn upload(&self, upload: &Upload) -> Result<Accepted> {
        let raw = match serde_json::to_vec(upload) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let large = raw.len() > PAGE_LIMIT;
        match upload.batch.validate(raw.len(), large) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let stream = upload.checkpoint.scope.stream;
        let kind = if large { "object" } else { "changes" };
        let request = self
            .relay
            .http
            .post(self.relay.origin.api(&format!("streams/{stream}/{kind}")))
            .bearer_auth(&self.session.access)
            .header("Content-Type", "application/json")
            .body(raw);
        send(request, 32768).await
    }

    /// Resume from a captured head. The local database authenticates authors and commits the cursor.
    pub async fn page(&self, id: Uuid, range: Range) -> Result<Delivery> {
        let request = self.get(&format!("streams/{id}/changes")).query(&range);
        let page: Delivery = match send(request, OBJECT_LIMIT).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let size = match serde_json::to_vec(&page) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match page.next(
            Cursor {
                generation: range.generation,
                position: range.after,
            },
            size.len(),
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        if range.through.is_some_and(|head| head != page.head) {
            return Err(Error::Integrity);
        }
        Ok(page)
    }

    /// Call only after the matching page commit.
    pub async fn acknowledge(&self, id: Uuid, cursor: Cursor) -> Result<ReceiptState> {
        send(self.post(&format!("streams/{id}/ack"), &cursor), 2048).await
    }

    /// One authoritative immutable roster and optional device packet.
    pub async fn admission(&self, id: Uuid, epoch: i64) -> Result<Admission> {
        send(
            self.get(&format!("streams/{id}/epochs/{epoch}")),
            SNAPSHOT_LIMIT + 2 * 1024 * 1024,
        )
        .await
    }

    /// Directory output must still be pinned independently by the caller.
    pub async fn contact(&self, address: Address) -> Result<Contact> {
        let result: Contact = match send(self.post("devices/contact", &address), 24576).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if result.account != address.account || result.identity.device != address.device {
            return Err(Error::Integrity);
        }
        Ok(result)
    }

    /// The caller has already verified the owner fingerprint and history policy.
    pub async fn accept(&self, request: &Accept) -> Result<()> {
        send(self.post("invitations/accept", request), 256).await
    }

    /// The current membership must authorize the transition from the previous stream.
    pub async fn rotate(&self, change: &Rotation) -> Result<()> {
        let id = match change.membership.roster.parent {
            Some(scope) => scope.stream,
            None => return Err(Error::Integrity),
        };
        send(self.post(&format!("streams/{id}/rotate"), change), 256).await
    }

    /// Only the service administrator can issue an account enrollment.
    pub async fn invite_account(&self, subject: Option<&str>) -> Result<String> {
        send(
            self.post("accounts/invite", &serde_json::json!({"subject":subject})),
            2048,
        )
        .await
    }

    /// Remove an old device session. Archive owners must separately revoke the corresponding grants.
    pub async fn revoke(&self, id: Uuid) -> Result<()> {
        let request = self
            .relay
            .http
            .delete(self.relay.origin.api(&format!("devices/{id}")))
            .bearer_auth(&self.session.access);
        send(request, 256).await
    }

    /// Terminate this session family.
    pub async fn logout(&self) -> Result<()> {
        send(self.post("auth/logout", &()), 256).await
    }
}

/// Only positive evidence of an unavailable network authorizes private Git fallback.
pub(crate) async fn send<T: DeserializeOwned>(request: RequestBuilder, limit: usize) -> Result<T> {
    let response = match open(request.timeout(std::time::Duration::from_secs(35))).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    io::read(response, limit).await
}

/// Preserve network failure classification for the live and request paths.
pub(crate) async fn open(request: RequestBuilder) -> Result<reqwest::Response> {
    match request.send().await {
        Ok(response) => Ok(response),
        Err(error) => {
            let mut source = error.source();
            let mut offline = false;
            while let Some(cause) = source {
                if cause.is::<rustls::Error>() {
                    return Err(Error::Trust);
                }
                if let Some(io) = cause.downcast_ref::<std::io::Error>() {
                    use std::io::ErrorKind::*;
                    offline |= matches!(
                        io.kind(),
                        NotConnected | NetworkUnreachable | HostUnreachable | ConnectionRefused
                    );
                }
                source = cause.source();
            }
            if offline {
                Err(Error::Offline)
            } else if error.is_timeout() || error.is_connect() {
                Err(Error::Rejected(503))
            } else {
                Err(Error::Request(error.without_url()))
            }
        }
    }
}
