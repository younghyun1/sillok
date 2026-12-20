//! Preserve stable diagnostic codes without relaying subprocess output.
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Git cache unavailable")]
    Locked,
    #[error("Git history or object failed validation")]
    Integrity,
    #[error("Git operation failed ({0})")]
    Git(&'static str),
}

impl Error {
    /// Network commands can be repeated after a new comparison with the remote.
    pub fn is_retryable(&self) -> bool {
        matches!(self, Self::Git("git_timeout" | "git_command" | "git_pipe"))
    }
}
