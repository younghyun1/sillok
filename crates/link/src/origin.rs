//! Explicit origin boundary shared by REST, callbacks, passkeys and live connections.

use crate::{Error, Result};
use url::Url;

/// Normalized HTTPS origin. Requests are built from fixed route templates only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin(Url);

impl Origin {
    /// Refuse user-info, fragments, query strings, non-root paths and non-secure schemes.
    pub fn parse(input: &str) -> Result<Self> {
        if input.len() > 2048 || input.contains(['\\', '\n', '\r', '\t']) {
            return Err(Error::Origin);
        }
        let url = match Url::parse(input) {
            Ok(value) => value,
            Err(_) => return Err(Error::Origin),
        };
        if url.scheme() != "https"
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port() == Some(0)
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(Error::Origin);
        }
        Ok(Self(url))
    }

    /// Used for exact Origin header matching and scoped credential storage.
    pub fn as_str(&self) -> &str {
        self.0.as_str().trim_end_matches('/')
    }

    /// The caller cannot replace the scheme, host or port through a route string.
    pub fn api(&self, route: &str) -> Url {
        let mut url = self.0.clone();
        url.set_path(&format!("/v2/{route}"));
        url
    }
}
