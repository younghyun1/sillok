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
    OBJECT_LIMIT, PAGE_LIMIT,
    account::Session,
    authorization::{Exchange, Renew, Start},
    directory::{Admission, Head, ReceiptState},
    download::Download,
    membership::{SNAPSHOT_LIMIT, Signed},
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
        let downloaded = match self.download(id, range).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(downloaded.into_parts().0)
    }

    /// Send an immutable checked response to the replica. Avoid re-encoding an entire sealed page.
    pub async fn download(&self, id: Uuid, range: Range) -> Result<Download> {
        let request = self
            .get(&format!("streams/{id}/changes"))
            .query(&range)
            .timeout(std::time::Duration::from_secs(35));
        let response = match open(request).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let raw = match io::body(response, OBJECT_LIMIT).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let decoded = if raw.len() <= 32 * 1024 {
            Download::decode(&raw, range)
        } else {
            match tokio::task::spawn_blocking(move || Download::decode(&raw, range)).await {
                Ok(value) => value,
                Err(_) => return Err(Error::Integrity),
            }
        };
        match decoded {
            Ok(value) => Ok(value),
            Err(sillok_wire::Error::Scope) => Err(Error::Integrity),
            Err(error) => Err(error.into()),
        }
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
