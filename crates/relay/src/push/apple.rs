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
