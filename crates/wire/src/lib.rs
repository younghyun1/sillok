//! Versioned exchange objects. No transport or persistence side effects.
#![forbid(unsafe_code)]

pub mod account;
#[cfg(not(target_arch = "wasm32"))]
pub mod backup;
pub mod box_key;
pub mod checkpoint;
#[cfg(not(target_arch = "wasm32"))]
pub mod codec;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod codec_tests;
pub mod device;
mod durable;
pub mod envelope;
pub mod grant;
pub mod inbox;
mod json_size;
pub mod local;
pub mod protocol;
pub mod update;

/// A sealed page cannot be accepted beyond this size without explicit large-object framing.
pub const PAGE_LIMIT: usize = 512 * 1024;
pub const PAGE_COUNT: usize = 128;
pub const OBJECT_LIMIT: usize = 2 * 1024 * 1024;
pub const VERSION: u16 = 2;

pub type Result<T> = std::result::Result<T, Error>;

/// Error displays are content-free, including when supplied bytes are invalid.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("malformed protected data")]
    Invalid,
    #[error("unsupported protocol or protection suite")]
    Version,
    #[error("authentication failed")]
    Authentication,
    #[error("unexpected archive, epoch, member or device")]
    Scope,
    #[error("message exceeds the configured limit")]
    Limit,
    #[error("credentials do not satisfy the local policy")]
    Credentials,
    #[error("system randomness unavailable")]
    Entropy(#[from] getrandom::Error),
    #[error("data encoding failed")]
    Encoding(#[from] serde_json::Error),
    #[error("password derivation failed")]
    Derivation(#[from] argon2::Error),
    #[error("encryption failed")]
    Encrypt(#[from] age::EncryptError),
    #[error("recipient could not open this object")]
    Decrypt(#[from] age::DecryptError),
    #[error("invalid change")]
    Domain(#[from] sillok_core::Error),
}

impl Error {
    /// Repeating an invalid object can never repair it.
    pub fn is_retryable(&self) -> bool {
        false
    }
}
pub mod admission;
pub mod authorization;
pub mod baseline;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod compatibility;
pub mod directory;
pub mod download;
pub mod membership;
pub mod mirror;
pub mod pairing;
pub mod publisher;
pub mod push;
pub mod recovery;
mod rotation;
pub mod transfer;
pub mod web;
