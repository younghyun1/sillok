//! Shared HTTPS transport, HTTP/2 SSE hints and native account authorization.
#![forbid(unsafe_code)]
pub mod origin;
pub mod route;
pub mod tls;

pub type Result<T> = std::result::Result<T, Error>;

/// Diagnostic messages never include credentials, response bodies or authentication URLs.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid system browser callback")]
    InvalidCallback,
    #[error("expected a single HTTPS service origin")]
    Origin,
    #[error("invalid trust anchor or key file")]
    Trust,
    #[error("secure transport negotiation failed")]
    Tls(#[from] rustls::Error),
    #[error("service request failed")]
    Request(#[from] reqwest::Error),
    #[error("invalid service response")]
    Json(#[from] serde_json::Error),
    #[error("service response exceeded its size limit")]
    Limit,
    #[error("transport rejected the operation ({0})")]
    Rejected(u16),
    #[error("service authentication failed")]
    Authentication,
    #[error("device or membership revoked")]
    Revoked,
    #[error("connection unavailable")]
    Offline,
    #[error("unexpected service identity or cursor")]
    Integrity,
    #[error("invalid signed object")]
    Protocol(#[from] sillok_wire::Error),
    #[error("local communication failed")]
    Io(#[from] std::io::Error),
}

impl Error {
    /// Authentication and integrity errors must not authorize an alternate transport.
    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            Self::Offline | Self::Rejected(408 | 425 | 429 | 500..=599)
        )
    }
}
pub mod accounts;
pub mod client;
pub mod io;
pub mod live;
pub mod loopback;
#[cfg(feature = "quic")]
pub mod quic;
pub mod sse;
mod transfer;
