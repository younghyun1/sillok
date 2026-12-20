//! Input and replay failures shared across adapters.

/// A domain operation with an explicit failure.
pub type Result<T> = std::result::Result<T, Error>;

/// No error embeds user content.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid {0}")]
    Invalid(&'static str),
    #[error("unsupported version")]
    Version,
    #[error("time is outside the supported range")]
    Time(#[from] jiff::Error),
    #[error("invalid data")]
    Data(#[from] serde_json::Error),
    #[error("missing or inaccessible reference")]
    Reference,
    #[error("permission denied")]
    Denied,
    #[error("changed since this view was loaded")]
    Conflict,
    #[error("operation identifier reused for different data")]
    Collision,
    #[error("limit exceeded")]
    Limit,
}

impl Error {
    /// Reconciliation or user input must precede any new attempt.
    pub const fn is_retryable(&self) -> bool {
        false
    }
}
