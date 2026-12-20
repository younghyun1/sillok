//! Empty Web Push signals. Validate the exact provider authority before signing or sending.

use super::signing;
use crate::{
    error::{Error, Result},
    service::config::{secret, value},
};
use aws_lc_rs::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
use data_encoding::BASE64URL_NOPAD;
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use reqwest::{Client, RequestBuilder, Url};
use rustls::pki_types::{PrivatePkcs8KeyDer, pem::PemObject};
use serde_json::json;
use std::{env, sync::Arc};

pub struct Browser {
    key: Arc<EncodingKey>,
    pub public: String,
    contact: String,
}

/// Only allow known public service hosts and subscription paths. Request redirects are disabled.
pub fn endpoint(raw: &str) -> Result<Url> {
    let url = match Url::parse(raw) {
        Ok(value) => value,
        Err(_) => return Err(Error::Invalid),
    };
    let path = url.path();
    let allowed = match url.host_str() {
        Some("fcm.googleapis.com") => path.starts_with("/fcm/send/") || path.starts_with("/wp/"),
        Some("updates.push.services.mozilla.com") => path.starts_with("/wpush/v"),
        Some("web.push.apple.com") => path.starts_with("/"),
        _ => false,
    };
    if !allowed
        || url.scheme() != "https"
        || url.port().is_some()
        || url.password().is_some()
        || !url.username().is_empty()
        || url.fragment().is_some()
        || url.query().is_some()
        || path.len() < 12
    {
        return Err(Error::Invalid);
    }
    Ok(url)
}

impl Browser {
    /// Derive the browser subscription key from the VAPID PKCS#8 private key.
    pub fn load() -> Result<Option<Self>> {
        if env::var_os("SILLOK_VAPID_KEY_FILE").is_none() {
            return Ok(None);
        }
        let raw = match secret("SILLOK_VAPID_KEY_FILE") {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let secret = match PrivatePkcs8KeyDer::from_pem_slice(raw.as_bytes()) {
            Ok(key) => key,
            Err(_) => return Err(Error::Config),
        };
        let pair = match EcdsaKeyPair::from_pkcs8(
            &ECDSA_P256_SHA256_FIXED_SIGNING,
            secret.secret_pkcs8_der(),
        ) {
            Ok(v) => v,
            Err(_) => return Err(Error::Config),
        };
        let public = BASE64URL_NOPAD.encode(pair.public_key().as_ref());
        drop(pair);
        let key = Arc::new(EncodingKey::from_ec_der(secret.secret_pkcs8_der()));
        let contact = match value("SILLOK_VAPID_CONTACT") {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if !contact.starts_with("mailto:") && !contact.starts_with("https://") {
            return Err(Error::Config);
        }
        Ok(Some(Self {
            key,
            public,
            contact,
        }))
    }

    /// The subscription belongs to this VAPID key. The push body is always empty.
    pub async fn request(&self, http: &Client, token: &str) -> Result<RequestBuilder> {
        let url = match endpoint(token) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let expires = jiff::Timestamp::now().as_second() + 300;
        let claims =
            json!({"aud":url.origin().ascii_serialization(),"sub":self.contact,"exp":expires});
        let jwt = match signing::sign(Header::new(Algorithm::ES256), claims, &self.key).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let value = format!("vapid t={}, k={}", jwt.as_str(), self.public);
        let mut header = match reqwest::header::HeaderValue::from_str(&value) {
            Ok(h) => h,
            Err(_) => return Err(Error::Config),
        };
        header.set_sensitive(true);
        Ok(http
            .post(url)
            .header("Authorization", header)
            .header("TTL", "300")
            .header("Topic", "sillok-refresh")
            .header("Urgency", "low")
            .body(Vec::new()))
    }
}

#[cfg(test)]
mod tests {
    use super::endpoint;

    #[test]
    fn web_subscriptions_cannot_become_an_open_proxy() {
        for url in [
            "https://example.org/wpush/v2/a",
            "https://fcm.googleapis.com@127.0.0.1/fcm/send/token",
            "https://fcm.googleapis.com:8080/fcm/send/token",
            "https://fcm.googleapis.com/v1/projects/test/messages:send",
            "https://web.push.apple.com.other.org/abcdefghijkl",
            "http://fcm.googleapis.com/fcm/send/token",
        ] {
            assert!(endpoint(url).is_err());
        }
        assert!(endpoint("https://fcm.googleapis.com/fcm/send/token").is_ok());
    }
}
