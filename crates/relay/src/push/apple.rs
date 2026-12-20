//! Low-priority, collapsible APNs background signals with a single reused authorization token.

use super::signing::{self, Bearer};
use crate::{
    error::{Error, Result},
    service::config::{secret, value},
};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use reqwest::{Client, RequestBuilder, Version};
use serde_json::json;
use std::{env, sync::Arc};

pub struct Apple {
    key: Arc<EncodingKey>,
    team: String,
    kid: String,
    topic: String,
    host: &'static str,
    bearer: Option<Bearer>,
}

impl Apple {
    /// Opt in with an APNs signing key scoped to the application topic.
    pub fn load() -> Result<Option<Self>> {
        if env::var_os("SILLOK_APNS_KEY_FILE").is_none() {
            return Ok(None);
        }
        let pem = match secret("SILLOK_APNS_KEY_FILE") {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let key = match EncodingKey::from_ec_pem(pem.as_bytes()) {
            Ok(k) => Arc::new(k),
            Err(_) => return Err(Error::Config),
        };
        drop(pem);
        let team = match value("SILLOK_APNS_TEAM") {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let kid = match value("SILLOK_APNS_KEY_ID") {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let topic = match value("SILLOK_APNS_TOPIC") {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let host = match env::var("SILLOK_APNS_ENVIRONMENT").as_deref() {
            Ok("production") => "https://api.push.apple.com",
            Ok("sandbox") => "https://api.sandbox.push.apple.com",
            _ => return Err(Error::Config),
        };
        Ok(Some(Self {
            key,
            team,
            kid,
            topic,
            host,
            bearer: None,
        }))
    }

    /// APNs requires a fresh ES256 token every 20 to 60 minutes per provider connection.
    pub async fn request(&mut self, http: &Client, token: &str) -> Result<RequestBuilder> {
        if self.bearer.as_ref().is_none_or(|b| !b.fresh()) {
            let mut header = Header::new(Algorithm::ES256);
            header.kid = Some(self.kid.clone());
            let claims = json!({"iss":self.team,"iat":jiff::Timestamp::now().as_second()});
            let signed = match signing::sign(header, claims, &self.key).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            self.bearer = Some(Bearer::new(signed, 2700));
        }
        let Some(session) = &self.bearer else {
            return Err(Error::Unavailable);
        };
        Ok(http
            .post(format!("{}/3/device/{token}", self.host))
            .version(Version::HTTP_2)
            .bearer_auth(session.value.as_str())
            .header("apns-topic", &self.topic)
            .header("apns-push-type", "background")
            .header("apns-priority", "5")
            .header("apns-expiration", "0")
            .header("apns-collapse-id", "sillok-refresh")
            .json(&json!({"aps":{"content-available":1}})))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build the real HTTP request with a cached synthetic bearer. No network or credentials needed.
    #[tokio::test]
    async fn apple_sends_only_an_expiring_background_wake() -> Result<()> {
        let http = match sillok_link::tls::http(sillok_link::tls::Mode::Strict, None) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut sender = Apple {
            key: match EncodingKey::from_secret(b"unused") {
                Ok(value) => Arc::new(value),
                Err(_) => return Err(Error::Invalid),
            },
            team: String::new(),
            kid: String::new(),
            topic: "dev.cyh.sillok".to_owned(),
            host: "https://api.sandbox.push.apple.com",
            bearer: Some(Bearer::new(zeroize::Zeroizing::new("test".to_owned()), 90)),
        };
        let request = match sender.request(&http, "ffeeddccbbaa9988").await {
            Ok(builder) => match builder.build() {
                Ok(value) => value,
                Err(_) => return Err(Error::Invalid),
            },
            Err(error) => return Err(error),
        };
        assert_eq!(
            request.url().as_str(),
            "https://api.sandbox.push.apple.com/3/device/ffeeddccbbaa9988"
        );
        assert_eq!(request.version(), Version::HTTP_2);
        for (name, value) in [
            ("apns-push-type", "background"),
            ("apns-priority", "5"),
            ("apns-topic", "dev.cyh.sillok"),
            ("apns-expiration", "0"),
            ("apns-collapse-id", "sillok-refresh"),
        ] {
            assert!(
                request
                    .headers()
                    .get(name)
                    .is_some_and(|actual| actual == value)
            );
        }
        let Some(data) = request.body().and_then(reqwest::Body::as_bytes) else {
            return Err(Error::Invalid);
        };
        let body: serde_json::Value = match serde_json::from_slice(data) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        assert_eq!(body, json!({"aps":{"content-available":1}}));
        Ok(())
    }
}
