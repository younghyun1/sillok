//! FCM HTTP v1 data-only signals. No user-visible notification payload or high-priority bypass.

use super::signing::{self, Bearer};
use crate::{
    error::{Error, Result},
    service::config::secret,
};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use reqwest::{Client, RequestBuilder};
use serde::Deserialize;
use serde_json::json;
use std::{env, sync::Arc};
use zeroize::{ZeroizeOnDrop, Zeroizing};

const TOKEN: &str = "https://oauth2.googleapis.com/token";
const SCOPE: &str = "https://www.googleapis.com/auth/firebase.messaging";

#[derive(Deserialize, ZeroizeOnDrop)]
struct Credentials {
    project_id: String,
    private_key: String,
    client_email: String,
    token_uri: String,
}

#[derive(Deserialize)]
struct OAuth {
    access_token: String,
    expires_in: u64,
}

pub struct Firebase {
    email: String,
    key: Arc<EncodingKey>,
    endpoint: String,
    bearer: Option<Bearer>,
}

impl Firebase {
    /// Restrict both outgoing URLs, even when the environment credential is misconfigured.
    pub fn load() -> Result<Option<Self>> {
        if env::var_os("SILLOK_FCM_ACCOUNT_FILE").is_none() {
            return Ok(None);
        }
        let raw = match secret("SILLOK_FCM_ACCOUNT_FILE") {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut c: Credentials = match serde_json::from_str(&raw) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        drop(raw);
        if c.token_uri != TOKEN
            || c.project_id.is_empty()
            || !c
                .project_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(Error::Config);
        }
        let key = match EncodingKey::from_rsa_pem(c.private_key.as_bytes()) {
            Ok(k) => Arc::new(k),
            Err(_) => return Err(Error::Config),
        };
        let endpoint = format!(
            "https://fcm.googleapis.com/v1/projects/{}/messages:send",
            c.project_id
        );
        Ok(Some(Self {
            email: std::mem::take(&mut c.client_email),
            key,
            endpoint,
            bearer: None,
        }))
    }

    /// Keep refresh scoped to a single Google service account.
    async fn refresh(&self, http: &Client) -> Result<Bearer> {
        let at = jiff::Timestamp::now().as_second();
        let claims = json!({"iss":self.email,"scope":SCOPE,"aud":TOKEN,"iat":at,"exp":at+3600});
        let assertion = match signing::sign(Header::new(Algorithm::RS256), claims, &self.key).await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let response = match http
            .post(TOKEN)
            .form(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"),
                ("assertion", assertion.as_str()),
            ])
            .send()
            .await
        {
            Ok(value) => value,
            Err(_) => return Err(Error::Unavailable),
        };
        drop(assertion);
        let token: OAuth = match sillok_link::io::read(response, 16384).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if token.expires_in < 120 || token.access_token.is_empty() {
            return Err(Error::Unavailable);
        }
        Ok(Bearer::new(
            Zeroizing::new(token.access_token),
            token.expires_in - 90,
        ))
    }

    /// Normal-priority signals collapse to a single pending catch-up request.
    pub async fn request(&mut self, http: &Client, fid: &str) -> Result<RequestBuilder> {
        if self.bearer.as_ref().is_none_or(|b| !b.fresh()) {
            let session = match self.refresh(http).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            self.bearer = Some(session);
        }
        let Some(session) = &self.bearer else {
            return Err(Error::Unavailable);
        };
        let body = json!({"message":{"fid":fid,"data":{"wake":"2"},"android":{"collapse_key":"sillok-refresh","priority":"NORMAL","ttl":"300s"}}});
        Ok(http
            .post(&self.endpoint)
            .bearer_auth(session.value.as_str())
            .json(&body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build the real HTTP request with a cached synthetic bearer. No network or credentials needed.
    #[tokio::test]
    async fn firebase_sends_only_a_normal_priority_installation_wake() -> Result<()> {
        let http = match sillok_link::tls::http(sillok_link::tls::Mode::Strict, None) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut sender = Firebase {
            key: match EncodingKey::from_secret(b"unused") {
                Ok(value) => Arc::new(value),
                Err(_) => return Err(Error::Invalid),
            },
            email: String::new(),
            endpoint: "https://fcm.googleapis.com/v1/projects/test/messages:send".to_owned(),
            bearer: Some(Bearer::new(zeroize::Zeroizing::new("test".to_owned()), 90)),
        };
        let request = match sender.request(&http, "private-test-fid-12345").await {
            Ok(builder) => match builder.build() {
                Ok(value) => value,
                Err(_) => return Err(Error::Invalid),
            },
            Err(error) => return Err(error),
        };
        assert_eq!(
            request.url().as_str(),
            "https://fcm.googleapis.com/v1/projects/test/messages:send"
        );

        let Some(data) = request.body().and_then(reqwest::Body::as_bytes) else {
            return Err(Error::Invalid);
        };
        let body: serde_json::Value = match serde_json::from_slice(data) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        assert_eq!(
            body,
            json!({"message":{"fid":"private-test-fid-12345","data":{"wake":"2"},"android":{"collapse_key":"sillok-refresh","priority":"NORMAL","ttl":"300s"}}})
        );
        Ok(())
    }
}
