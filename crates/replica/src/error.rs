//! Errors are mapped to short redacted diagnostics at both storage and IPC boundaries.

use sillok::{error::SillokError, local::api::Reply};
use sillok_link::Error as Transport;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("vault unavailable")]
    Locked,
    #[error("local queue is busy")]
    Busy,
    #[error("archive requires reconciliation")]
    Integrity,
    #[error("sign in before synchronizing")]
    Login,
    #[error("service communication failed")]
    Link(#[from] Transport),
    #[error("storage rejected the change")]
    Store(#[from] SillokError),
    #[error("invalid signed data")]
    Wire(#[from] sillok_wire::Error),
    #[error("Git destination failed")]
    Git(&'static str),
    #[error("the requested transport is unavailable")]
    Unsupported,
}

impl Error {
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Link(e) => e.is_retryable(),
            Self::Busy => true,
            Self::Store(e) => e.is_retryable(),
            _ => false,
        }
    }

    /// Only an explicit network failure can arm automatic Git fallback.
    pub fn offline(&self) -> bool {
        matches!(self, Self::Link(Transport::Offline))
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::Login | Self::Link(Transport::Authentication) => "sign_in",
            Self::Link(Transport::Offline) => "offline",
            Self::Link(Transport::Revoked) => "access_denied",
            Self::Link(Transport::Origin) => "invalid_origin",
            Self::Link(Transport::Trust | Transport::Tls(_)) => "tls_policy",
            Self::Link(Transport::Rejected(429)) => "rate_limit",
            Self::Link(Transport::Rejected(501)) | Self::Unsupported => "transport_unavailable",
            Self::Link(Transport::Integrity | Transport::Protocol(_))
            | Self::Integrity
            | Self::Wire(_) => "verify_archive",
            Self::Link(_) => "connection_failed",
            Self::Locked => "vault_locked",
            Self::Busy => "busy",
            Self::Store(SillokError::InvalidOperation { code, .. }) => code,
            Self::Store(_) => "local_rejected",
            Self::Git(code) => code,
        }
    }

    /// Never echo response bodies, SQL, paths, tokens or cryptographic material.
    pub fn reply(&self) -> Reply {
        let message = match self {
            Self::Link(e) => e.to_string(),
            Self::Store(SillokError::InvalidOperation { message, .. }) => message.clone(),
            _ => self.to_string(),
        };
        Reply::Failure {
            code: self.code().into(),
            message,
            retry: self.is_retryable(),
        }
    }
}

/// Preserve client diagnostics while the service backup uses the same Git driver.
impl From<sillok_git::error::Error> for Error {
    fn from(error: sillok_git::error::Error) -> Self {
        use sillok_git::error::Error as Git;
        match error {
            Git::Locked => Self::Locked,
            Git::Integrity => Self::Integrity,
            Git::Git(code) => Self::Git(code),
        }
    }
}
