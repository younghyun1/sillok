//! Code exchange against one configured Keycloak issuer. No arbitrary discovery or redirect URLs.

use crate::{
    database::accounts,
    error::{Error, Result},
};
use jiff::{SignedDuration, Timestamp};
use reqwest::Client;
use serde::Deserialize;
use sillok_link::{io, origin::Origin};
use sillok_wire::authorization::{Exchange, Start};
use url::Url;
use zeroize::{Zeroize, Zeroizing};

/// Confidential client with an exact issuer and configured strong authentication context.
pub struct Provider {
    issuer: String,
    client_id: String,
    secret: Zeroizing<String>,
    acr: String,
    callback: Url,
    client: Client,
}

#[derive(Deserialize)]
struct Token {
    access_token: String,
}

impl Drop for Token {
    fn drop(&mut self) {
        self.access_token.zeroize();
    }
}

/// No ID token or bearer value supplied directly by a client is accepted as identity.
#[derive(Deserialize)]
struct Claims {
    active: bool,
    iss: String,
    sub: String,
    client_id: String,
    acr: String,
    auth_time: i64,
    exp: i64,
}

impl Provider {
    /// Validate all security-sensitive values before listening.
    pub fn new(
        issuer: String,
        client_id: String,
        secret: Zeroizing<String>,
        acr: String,
        origin: &Origin,
        client: Client,
    ) -> Result<Self> {
        let url = match Url::parse(&issuer) {
            Ok(value) => value,
            Err(_) => return Err(Error::Config),
        };
        if url.scheme() != "https"
            || url.host().is_none()
            || url.as_str() != issuer
            || issuer.ends_with('/')
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || secret.len() < 24
            || client_id.is_empty()
            || acr.is_empty()
            || matches!(acr.as_str(), "0" | "1")
        {
            return Err(Error::Config);
        }
        Ok(Self {
            issuer,
            client_id,
            secret,
            acr,
            callback: origin.api("auth/callback"),
            client,
        })
    }

    /// Build a first-party browser navigation with mandatory S256, fresh authentication and user verification.
    pub fn authorize(&self, start: &Start) -> Result<String> {
        let mut url = match Url::parse(&format!("{}/protocol/openid-connect/auth", self.issuer)) {
            Ok(value) => value,
            Err(_) => return Err(Error::Config),
        };
        url.query_pairs_mut()
            .append_pair("client_id", &self.client_id)
            .append_pair("redirect_uri", self.callback.as_str())
            .append_pair("scope", "openid")
            .append_pair("response_type", "code")
            .append_pair("code_challenge_method", "S256")
            .append_pair("code_challenge", &start.challenge)
            .append_pair("state", &start.state)
            .append_pair("max_age", "0")
            .append_pair("prompt", "login")
            .append_pair("acr_values", &self.acr);
        Ok(url.into())
    }

    /// Authenticate to fixed token and introspection endpoints over validated TLS with redirects disabled.
    async fn post<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        fields: &[(&str, &str)],
    ) -> Result<T> {
        let url = format!("{}/protocol/openid-connect/{path}", self.issuer);
        let response = match self
            .client
            .post(url)
            .basic_auth(&self.client_id, Some(self.secret.as_str()))
            .form(fields)
            .send()
            .await
        {
            Ok(response) => response,
            Err(_) => return Err(Error::Unavailable),
        };
        if response.status().is_server_error() {
            return Err(Error::Unavailable);
        }
        match io::read(response, 128 * 1024).await {
            Ok(value) => Ok(value),
            Err(_) => Err(Error::Unauthorized),
        }
    }

    /// The MFA claim, issuer, session recency and client binding all come from authenticated introspection.
    pub async fn exchange(&self, request: &Exchange) -> Result<([u8; 32], Timestamp)> {
        let token: Token = match self
            .post(
                "token",
                &[
                    ("grant_type", "authorization_code"),
                    ("code", &request.code),
                    ("code_verifier", &request.verifier),
                    ("redirect_uri", self.callback.as_str()),
                ],
            )
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let claims: Claims = match self
            .post(
                "token/introspect",
                &[
                    ("token", &token.access_token),
                    ("token_type_hint", "access_token"),
                ],
            )
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        drop(token);
        let at = Timestamp::now();
        let strong = match Timestamp::from_second(claims.auth_time) {
            Ok(value) => value,
            Err(_) => return Err(Error::Unauthorized),
        };
        if !claims.active
            || claims.iss != self.issuer
            || claims.sub.is_empty()
            || claims.sub.len() > 255
            || claims.client_id != self.client_id
            || claims.acr != self.acr
            || claims.exp <= at.as_second()
            || at.duration_since(strong) > SignedDuration::from_mins(5)
            || strong.duration_since(at) > SignedDuration::from_secs(30)
        {
            return Err(Error::Unauthorized);
        }
        Ok((accounts::subject(&self.issuer, &claims.sub), strong))
    }

    /// Validate the issuer parameter on providers that return it in the authorization response.
    pub fn matches(&self, value: &str) -> bool {
        self.issuer == value
    }

    /// Bind an account enrollment to an opaque provider subject when supplied by an administrator.
    pub fn subject(&self, raw: &str) -> [u8; 32] {
        accounts::subject(&self.issuer, raw)
    }
}
