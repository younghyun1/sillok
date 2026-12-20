//! Stable content-free responses. Never reflect driver, token, URL or ciphertext details.

use axum::{
    Json,
    http::{HeaderValue, StatusCode, header::RETRY_AFTER},
    response::{IntoResponse, Response},
};
use diesel::result::{DatabaseErrorKind, Error as Query};
use serde::Serialize;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("missing or invalid service configuration")]
    Config,
    #[error("database pool unavailable")]
    Pool,
    #[error("database unavailable")]
    Connection(#[from] diesel::result::ConnectionError),
    #[error("database request failed")]
    Database(#[from] Query),
    #[error("migration failed")]
    Migration,
    #[error("sign in again")]
    Unauthorized,
    #[error("choose a longer, uncommon password")]
    Password,
    #[error("permission denied")]
    Forbidden,
    #[error("revision does not match")]
    Stale,
    #[error("invalid signed message")]
    Wire(#[from] sillok_wire::Error),
    #[error("invalid JSON")]
    Json(#[from] serde_json::Error),
    #[error("invalid request")]
    Invalid,
    #[error("invalid time")]
    Clock(#[from] jiff::Error),
    #[error("account quota exceeded")]
    Quota,
    #[error("request too large")]
    Limit,
    #[error("rate limited")]
    Busy,
    #[error("stream requires reconciliation")]
    Conflict,
    #[error("service unavailable")]
    Unavailable,
    #[error("transport configuration failed")]
    Transport(#[from] sillok_link::Error),
    #[error("service I/O failed")]
    Io(#[from] std::io::Error),
}

impl Error {
    /// Machine codes are stable across schema and provider changes.
    pub fn response(&self) -> (StatusCode, &'static str) {
        use StatusCode as S;
        match self {
            Self::Password => (S::UNPROCESSABLE_ENTITY, "password_policy"),
            Self::Unauthorized => (S::UNAUTHORIZED, "authentication"),
            Self::Forbidden | Self::Database(Query::NotFound) => (S::FORBIDDEN, "denied"),
            Self::Stale => (S::PRECONDITION_FAILED, "stale_epoch"),
            Self::Conflict
            | Self::Database(Query::DatabaseError(DatabaseErrorKind::UniqueViolation, _)) => {
                (S::CONFLICT, "reconcile")
            }
            Self::Wire(_) | Self::Invalid | Self::Json(_) => (S::BAD_REQUEST, "invalid_request"),
            Self::Quota => (S::INSUFFICIENT_STORAGE, "quota"),
            Self::Limit => (S::PAYLOAD_TOO_LARGE, "limit"),
            Self::Busy => (S::TOO_MANY_REQUESTS, "rate_limit"),
            Self::Pool
            | Self::Unavailable
            | Self::Connection(_)
            | Self::Database(Query::DatabaseError(DatabaseErrorKind::SerializationFailure, _)) => {
                (S::SERVICE_UNAVAILABLE, "unavailable")
            }
            _ => (S::INTERNAL_SERVER_ERROR, "service_error"),
        }
    }

    /// Safe operational detail for the local administrator, separate from the public error code.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Config => "configuration",
            Self::Pool => "pool",
            Self::Connection(_) => "database_connection",
            Self::Database(_) => "query",
            Self::Migration => "migration",
            Self::Wire(_) => "protocol",
            Self::Json(_) => "json",
            Self::Clock(_) => "clock",
            Self::Transport(_) => "transport",
            Self::Io(_) => "io",
            other => other.response().1,
        }
    }

    /// Only transient failures permit a bounded retry.
    pub fn is_retryable(&self) -> bool {
        matches!(
            self.response().0,
            StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE
        )
    }
}

/// This extension never travels on the wire. The request observer consumes it once.
#[derive(Clone, Copy)]
pub(crate) struct Diagnostic {
    pub code: &'static str,
    pub kind: &'static str,
    pub retryable: bool,
}

#[derive(Serialize)]
struct Failure {
    code: &'static str,
    retryable: bool,
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, code) = self.response();
        let mut response = (
            status,
            Json(Failure {
                code,
                retryable: self.is_retryable(),
            }),
        )
            .into_response();
        if status.is_server_error() {
            response.extensions_mut().insert(Diagnostic {
                code,
                kind: self.kind(),
                retryable: self.is_retryable(),
            });
        }
        if self.is_retryable() {
            response
                .headers_mut()
                .insert(RETRY_AFTER, HeaderValue::from_static("10"));
        }
        response
    }
}
