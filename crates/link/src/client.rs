//! Native service client. Every request goes to a fixed origin with redirects disabled.

use crate::{
    Error, Result, io,
    origin::Origin,
    route::Route,
    tls::{self, Mode},
};
use reqwest::{Client, RequestBuilder};
use serde::{Serialize, de::DeserializeOwned};
use sillok_wire::{
    account::Session,
    authorization::{Exchange, Renew, Start},
    codec::{BINARY, CAPABILITY, Codec},
    directory::{Admission, Head, ReceiptState},
    membership::{SNAPSHOT_LIMIT, Signed},
    protocol::Cursor,
};
use std::error::Error as _;
use uuid::Uuid;

/// Reuse connections within a single authenticated origin and policy only.
#[derive(Clone)]
pub struct Relay {
    pub origin: Origin,
    pub(crate) http: Client,
    #[cfg(feature = "quic")]
    pub(crate) tls: Option<std::sync::Arc<rustls::ClientConfig>>,
}

impl Relay {
    /// Allocate transport state only for profiles with a configured service.
    pub fn new(origin: Origin, mode: Mode, ca: Option<&[u8]>) -> Result<Self> {
        Self::via(origin, mode, ca, &Route::default())
    }

    /// Local sockets replace only the network connection. The HTTPS identity stays pinned.
    pub fn via(origin: Origin, mode: Mode, ca: Option<&[u8]>, route: &Route) -> Result<Self> {
        let http = match tls::multiplexed(mode, ca, route) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        #[cfg(feature = "quic")]
        let tls = if route.is_local() {
            None
        } else {
            let config = match tls::client(mode, ca) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            Some(std::sync::Arc::new(config))
        };
        Ok(Self {
            origin,
            http,
            #[cfg(feature = "quic")]
            tls,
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
        if raw != format!("{}/signin/#{}", self.origin.as_str(), start.state) {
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
            codec: Codec::Json,
            session,
        }
    }
}

pub struct User<'a> {
    pub(crate) relay: &'a Relay,
    codec: Codec,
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
        match self.directory().await {
            Ok((heads, _)) => Ok(heads),
            Err(error) => Err(error),
        }
    }

    /// Bind transfer negotiation to this directory snapshot. The returned user
    /// borrows the same credentials and defaults to JSON on every older relay.
    pub async fn directory(&self) -> Result<(Vec<Head>, Self)> {
        let request = self
            .get("streams")
            .timeout(std::time::Duration::from_secs(35));
        let response = match open(request).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut advertised = response.headers().get_all(CAPABILITY).iter();
        let codec = match (advertised.next(), advertised.next()) {
            (Some(value), None) if value.as_bytes() == BINARY.as_bytes() => Codec::BinaryV1,
            _ => Codec::Json,
        };
        let heads = match io::read(response, 256 * 1024).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok((
            heads,
            Self {
                codec,
                relay: self.relay,
                session: self.session,
            },
        ))
    }

    /// Never probe a server by retrying a potentially committed POST.
    pub fn codec(&self) -> Codec {
        self.codec
    }

    /// First publish binds the owner identity and the public genesis checkpoint.
    pub async fn publish(&self, doc: &Signed) -> Result<()> {
        send(self.post("streams", doc), 256).await
    }

    /// Retrieve an owner-authorized generation change over authenticated HTTPS.
    pub async fn recovery(&self, id: Uuid) -> Result<sillok_wire::recovery::Restoration> {
        send(self.get(&format!("streams/{id}/recovery")), 65536).await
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
                    // Hyper and Tokio can nest multiple I/O errors. source() skips each
                    // immediate payload, which can hide a certificate failure from the caller.
                    if let Some(inner) = io.get_ref() {
                        source = Some(inner);
                        continue;
                    }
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
