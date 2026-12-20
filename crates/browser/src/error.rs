//! Only short local codes cross the worker interface, even on JSON, SQL and provider failures.
use sillok::error::SillokError;

pub(crate) type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error("vault_unavailable")]
    Locked,
    #[error("limit_exceeded")]
    Limit,
    #[error("storage_integrity")]
    Storage,
    #[error("invalid_request")]
    Invalid,
    #[cfg(target_arch = "wasm32")]
    #[error("verify_archive")]
    Trust,
    #[error("save_failed")]
    Pending,
    #[error("{0}")]
    Form(&'static str),
    #[cfg(target_arch = "wasm32")]
    #[error("sign_in_required")]
    Login,
    #[error("{}",.0.code())]
    Vault(#[from] SillokError),
    #[error("invalid_request")]
    Json(#[from] serde_json::Error),
    #[error("verification_failed")]
    Wire(#[from] sillok_wire::Error),
}

impl From<&'static str> for Error {
    fn from(text: &'static str) -> Self {
        Self::Form(text)
    }
}
