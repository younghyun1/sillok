//! Process-local network routing. A relay can never choose a client's filesystem path.
use crate::{Error, Result};
use std::path::{Path, PathBuf};

/// The public HTTPS origin always drives the certificate and authority checks.
#[derive(Default)]
pub struct Route(Option<PathBuf>);

impl Route {
    /// Refuse invalid paths and unsupported targets before the first credential exchange.
    pub fn socket(path: PathBuf) -> Result<Self> {
        if !cfg!(unix)
            || !path.is_absolute()
            || path.file_name().is_none()
            || path
                .components()
                .any(|part| part == std::path::Component::ParentDir)
        {
            return Err(Error::Origin);
        }
        #[cfg(unix)]
        if std::os::unix::net::SocketAddr::from_pathname(&path).is_err() {
            return Err(Error::Origin);
        }
        Ok(Self(Some(path)))
    }

    /// WebTransport requires UDP. Socket routes must stay on HTTP/2.
    pub const fn is_local(&self) -> bool {
        self.0.is_some()
    }

    pub(crate) fn path(&self) -> Option<&Path> {
        self.0.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_implicit_network_fallback() {
        assert!(!Route::default().is_local());
        for name in ["", "relative/relay", "/", "/run/../relay", "/a\0b"] {
            assert!(Route::socket(PathBuf::from(name)).is_err());
        }
        assert_eq!(
            Route::socket(PathBuf::from("/run/sillok/relay.sock")).is_ok(),
            cfg!(unix)
        );
    }
}
