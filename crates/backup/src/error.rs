//! Only redacted categories and public object IDs are safe for unattended logs.
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid configuration or protected file")]
    Config,
    #[error("invalid backup destination or deployment SSH options")]
    Destination,
    #[error("use distinct hybrid age recipients for the database and key escrow")]
    Recipient,
    #[error("another backup owns the state directory")]
    Busy,
    #[error("protected local file operation failed")]
    Io(#[from] std::io::Error),
    #[error("Git operation failed")]
    Git(#[from] sillok_git::error::Error),
    #[error("remote tip differs from the last receipt and pending commit")]
    Diverged,
    #[error("the pinned revision is missing from the requested backup history")]
    History,
    #[error("missing, corrupt or untrusted backup inventory")]
    Integrity,
    #[error("backup signature operation failed")]
    Signature(#[from] sillok_wire::Error),
    #[error("snapshot exceeds the publication bound")]
    Limit,
    #[error("database block compression failed")]
    Compression,
    #[error("pg_dump failed, check the backup role, PostgreSQL version and socket")]
    Database,
    #[error("pg_restore could not confirm a complete Sillok catalog")]
    Catalog,
    #[error("the stored account binding does not match this escrow key")]
    Binding,
    #[error("age failed, check the executable and hybrid recovery keys")]
    Age,
    #[error("operation exceeded its time budget")]
    Timeout,
    #[error("worker terminated before completion")]
    Worker,
}

impl Error {
    /// Automated retries never relax validation or replace an unexpected remote head.
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Git(error) => error.is_retryable(),
            Self::Database | Self::Timeout | Self::Busy | Self::Io(_) => true,
            _ => false,
        }
    }
}
