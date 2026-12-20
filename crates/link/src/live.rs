//! A live channel carries lossy hints. Durable traffic always uses the same HTTPS client.

use crate::{Error, Result, client::User, sse};
use sillok_wire::transfer::Notice;
use tokio::time::{Duration, timeout};

/// QUIC must be selected explicitly and compiled in. A policy failure never negotiates down.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Transport {
    #[default]
    Sse,
    Quic,
}

pub enum Live {
    Sse(sse::Events),
    #[cfg(feature = "quic")]
    Quic(Box<crate::quic::Events>),
}

impl User<'_> {
    /// Require Ready before the first durable read to close the catch-up race.
    pub async fn subscribe(&self, transport: Transport) -> Result<Live> {
        match timeout(Duration::from_secs(15), self.connect(transport)).await {
            Ok(result) => result,
            Err(_) => Err(Error::Rejected(504)),
        }
    }

    /// Try the preferred channel once per session. Only absent support or an unreachable UDP path
    /// permits HTTP/2, with the original HTTPS pool and an unchanged TLS policy.
    pub async fn preferred(&self, transport: Transport) -> Result<Live> {
        if transport == Transport::Quic {
            match timeout(Duration::from_millis(2500), self.subscribe(transport)).await {
                Ok(Ok(stream)) => return Ok(stream),
                Err(_) | Ok(Err(Error::Rejected(404 | 405 | 501 | 504))) => {}
                Ok(Err(Error::Io(error)))
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::AddrNotAvailable
                            | std::io::ErrorKind::NetworkUnreachable
                            | std::io::ErrorKind::PermissionDenied
                            | std::io::ErrorKind::Unsupported
                    ) => {}
                Ok(Err(error)) => return Err(error),
            }
        }
        self.subscribe(Transport::Sse).await
    }

    async fn connect(&self, transport: Transport) -> Result<Live> {
        let mut live = match transport {
            Transport::Sse => {
                let events = match sse::Events::open(self).await {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Live::Sse(events)
            }
            #[cfg(feature = "quic")]
            Transport::Quic => {
                let events = match crate::quic::Events::open(self).await {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Live::Quic(Box::new(events))
            }
            #[cfg(not(feature = "quic"))]
            Transport::Quic => return Err(Error::Rejected(501)),
        };
        let first = match live.receive().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match first {
            Notice::Ready => Ok(live),
            _ => Err(Error::Integrity),
        }
    }
}

impl Live {
    /// Record the selected channel independently of the user's persisted preference.
    pub const fn transport(&self) -> Transport {
        match self {
            Self::Sse(_) => Transport::Sse,
            #[cfg(feature = "quic")]
            Self::Quic(_) => Transport::Quic,
        }
    }
    /// Cancellation-safe when a local write or session refresh interrupts a partial frame.
    pub async fn receive(&mut self) -> Result<Notice> {
        match self {
            Self::Sse(stream) => stream.receive().await,
            #[cfg(feature = "quic")]
            Self::Quic(stream) => stream.receive().await,
        }
    }
}
