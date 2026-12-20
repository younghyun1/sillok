//! Browser session metadata. Both bearer credentials stay in Secure, HttpOnly cookies.

use crate::{
    Result, VERSION,
    account::Session,
    authorization::{Renew, s256},
    device::Device,
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The public challenge permits a device signature but is not a valid session token.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebSession {
    pub account: Uuid,
    pub device: Uuid,
    pub expires: Timestamp,
    pub challenge: String,
}

impl From<&Session> for WebSession {
    fn from(value: &Session) -> Self {
        Self {
            account: value.account,
            device: value.device,
            expires: value.expires,
            challenge: s256(&value.refresh),
        }
    }
}

impl WebSession {
    /// The same-origin service fills the empty field from the protected refresh cookie.
    pub fn renew(&self, device: &Device) -> Result<Renew> {
        if self.device != device.id {
            return Err(crate::Error::Authentication);
        }
        let proof = match device.attest("rotate-session", &(VERSION, device.id, &self.challenge)) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Renew {
            device: device.id,
            refresh: String::new(),
            proof,
        })
    }
}
