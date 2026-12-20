//! Optional opaque wake registration. Push providers never receive a task, deadline or archive ID.

use serde::{Deserialize, Serialize};
use zeroize::ZeroizeOnDrop;

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Service {
    Apns,
    Fcm,
    Browser,
}

/// Each authenticated installation may register at most one endpoint.
#[derive(Serialize, Deserialize, ZeroizeOnDrop)]
#[serde(deny_unknown_fields)]
pub struct Registration {
    #[zeroize(skip)]
    pub service: Service,
    pub token: String,
}

/// Anonymous capability information. The public VAPID application key is not a credential.
#[derive(Debug, Serialize, Deserialize, Default)]
pub struct Capabilities {
    pub apns: bool,
    pub fcm: bool,
    pub web: Option<String>,
}

impl Registration {
    /// Do not send an empty token to any provider. Browser origins need an additional server allowlist.
    pub fn valid(&self) -> bool {
        let token = &self.token;
        if !(16..=4096).contains(&token.len()) || !token.bytes().all(|b| b.is_ascii_graphic()) {
            return false;
        }
        match self.service {
            Service::Apns => {
                token.len() <= 512
                    && token.len().is_multiple_of(2)
                    && token.bytes().all(|b| b.is_ascii_hexdigit())
            }
            // FCM identifies an installation with an unpadded URL-safe FID.
            Service::Fcm => {
                token.len() <= 128
                    && token
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            }
            Service::Browser => token.starts_with("https://"),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::{Registration, Service};

    #[test]
    fn firebase_accepts_installations_instead_of_legacy_registration_tokens() {
        let mut registration = Registration {
            service: Service::Fcm,
            token: "fresh_device-synthetic".into(),
        };
        assert!(registration.valid());
        registration.token.push_str(":legacy");
        assert!(!registration.valid());
    }
}
