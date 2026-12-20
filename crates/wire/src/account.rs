//! Opaque account and device handles exchanged after strong authentication.

use crate::device::Identity;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Registration associates a public device with an authenticated account.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Enrollment {
    pub device: Identity,
    pub invite: Option<String>,
}

/// Credentials have no Debug representation.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Session {
    pub account: Uuid,
    pub device: Uuid,
    pub access: String,
    pub expires: Timestamp,
    pub refresh: String,
}

impl Drop for Session {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.access.zeroize();
        self.refresh.zeroize();
    }
}
