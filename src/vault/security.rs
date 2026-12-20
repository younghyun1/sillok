//! On-demand, non-secret inventory. A configured policy is distinct from a negotiated handshake.
use super::profile::Vault;
use crate::error::SillokError as Error;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use sillok_wire::box_key::Cost;

/// Only public algorithms, versions, counts and policies. No identifiers, salts or verification material.
#[derive(Deserialize, Serialize)]
pub struct Layer {
    pub label: String,
    pub detail: String,
}

impl Layer {
    fn new(label: &str, detail: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            detail: detail.into(),
        }
    }

    /// A complete row for native text and screen readers.
    pub fn line(&self) -> String {
        format!("{} · {}", self.label, self.detail)
    }
}

impl Vault {
    /// Report the active storage format and password parameters without inspecting a credential.
    #[cfg(not(target_arch = "wasm32"))]
    fn protection(&self) -> Result<(String, Cost), Error> {
        let cipher = match super::cipher::require_cipher(&self.conn) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok((format!("SQLCipher {cipher}"), self.header.cost))
    }

    #[cfg(target_arch = "wasm32")]
    fn protection(&self) -> Result<(String, Cost), Error> {
        Ok((
            "Encrypted IndexedDB blocks · XChaCha20-Poly1305".into(),
            Cost::PORTABLE,
        ))
    }

    /// Read bounded aggregate metadata locally. This never starts an authentication or sync attempt.
    pub fn security(&self) -> Result<Vec<Layer>, Error> {
        let (storage, cost) = match self.protection() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let (active, prior) = match self.conn.query_row(
            "SELECT count(*) FILTER(WHERE archive_key_epoch=archive_epoch),
                    count(*) FILTER(WHERE archive_key_epoch<archive_epoch)
             FROM archive_key JOIN archive ON archive_id=archive_key_archive_id",
            [],
            |row| <(i64, i64)>::try_from(row),
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let strict = match self
            .conn
            .query_row(
                "SELECT connection_strict FROM connection WHERE connection_id=1",
                [],
                |r| r.get::<_, bool>(0),
            )
            .optional()
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let tls = match strict {
            None => "Local only",
            Some(_) if cfg!(target_arch = "wasm32") => {
                "Browser managed · hybrid key agreement cannot be enforced"
            }
            Some(true) => "Strict TLS 1.3 · hybrid key agreement required",
            Some(false) => "Compatible TLS 1.3 · classical key agreement allowed",
        };
        let mut layers = vec![
            Layer::new("Local storage", storage),
            Layer::new(
                "Password",
                format!(
                    "Argon2id · {} MiB · {} passes",
                    cost.kib / 1024,
                    cost.passes
                ),
            ),
            Layer::new(
                "Archive keys",
                format!("{active} current · {prior} historical"),
            ),
            Layer::new(
                "Archive format",
                format!(
                    "v{} · XChaCha20-Poly1305 · Ed25519 events",
                    sillok_wire::VERSION
                ),
            ),
            Layer::new("Key delivery", "age · X25519 + ML-KEM-768 · testing only"),
            Layer::new("Membership and batches", "Ed25519 + ML-DSA-87"),
            Layer::new("Relay policy", tls),
        ];
        if cfg!(target_arch = "wasm32") {
            layers.push(Layer::new(
                "Browser signatures",
                "Experimental ML-DSA implementation",
            ));
        }
        layers.push(Layer::new(
            "Review status",
            "Use test data until independent review is complete.",
        ));
        Ok(layers)
    }
}
