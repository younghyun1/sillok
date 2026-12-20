//! Explicit deployment configuration. Secrets are mounted files, never command-line values.

use super::provider::Provider;
use crate::{
    database::connect::{Channel, Database},
    error::{Error, Result},
};
use sillok_link::{
    origin::Origin,
    tls::{self, Mode},
};
use std::{env, net::SocketAddr, path::PathBuf, sync::Arc};
use zeroize::{Zeroize, Zeroizing};

/// TLS termination and OAuth redirect origin are configured independently.
pub struct Settings {
    pub address: SocketAddr,
    pub origin: Origin,
    pub tls: Arc<rustls::ServerConfig>,
    pub provider: Provider,
    pub assets: Option<PathBuf>,
    pub push: Option<crate::push::dispatch::Providers>,
}

/// Only the literal compatibility setting can enable classical TLS 1.3 key exchange.
pub(crate) fn mode(name: &str) -> Result<Mode> {
    match env::var(name) {
        Ok(value) if value == "compatible" => Ok(Mode::Compatible),
        Ok(value) if value == "strict" => Ok(Mode::Strict),
        Err(env::VarError::NotPresent) => Ok(Mode::Strict),
        _ => Err(Error::Config),
    }
}

/// Enforce required variables without writing their values to logs.
pub(crate) fn value(key: &'static str) -> Result<String> {
    match env::var(key) {
        Ok(value) if !value.trim().is_empty() => Ok(value),
        _ => {
            tracing::error!(env_key = key, "Required configuration missing");
            Err(Error::Config)
        }
    }
}

/// A file-based credential excludes only trailing line endings.
pub(crate) fn secret(key: &'static str) -> Result<Zeroizing<String>> {
    let path = match value(key) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut raw = match std::fs::read_to_string(path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if raw.len() > 65536 {
        raw.zeroize();
        return Err(Error::Config);
    }
    raw.truncate(raw.trim_end_matches(['\r', '\n']).len());
    if raw.is_empty() {
        return Err(Error::Config);
    }
    Ok(Zeroizing::new(raw))
}

/// Optional deployment CA. A specified but unreadable anchor fails closed.
fn ca(key: &'static str) -> Result<Option<Arc<[u8]>>> {
    let Some(path) = env::var_os(key) else {
        return Ok(None);
    };
    let bytes = match std::fs::read(path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(Some(Arc::from(bytes)))
}

/// Dedicated connection secret for migrations. Runtime cannot silently reuse it.
pub fn database(migrate: bool) -> Result<Database> {
    connection(if migrate {
        "SILLOK_MIGRATION_URL_FILE"
    } else {
        "SILLOK_DATABASE_URL_FILE"
    })
}

/// Read the requested credential explicitly. The runtime never receives a recovery role.
pub(crate) fn connection(key: &'static str) -> Result<Database> {
    let dsn = match secret(key) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let channel = match env::var("SILLOK_DATABASE_TLS").as_deref() {
        #[cfg(unix)]
        Ok("unix") => Channel::Unix,
        _ => {
            let mode = match mode("SILLOK_DATABASE_TLS") {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let ca = match ca("SILLOK_DATABASE_CA") {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            Channel::Network(mode, ca)
        }
    };
    Ok(Database { dsn, channel })
}

/// Read startup files on a blocking worker before accepting requests.
pub fn load() -> Result<Settings> {
    let base = match value("SILLOK_ORIGIN") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let origin = match Origin::parse(&base) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let address = match value("SILLOK_LISTEN") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let address = match address.parse() {
        Ok(value) => value,
        Err(_) => return Err(Error::Config),
    };
    let server_mode = match mode("SILLOK_TLS") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let issuer_mode = match mode("SILLOK_ISSUER_TLS") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let issuer_ca = match ca("SILLOK_ISSUER_CA") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let client = match tls::http(issuer_mode, issuer_ca.as_deref()) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let issuer = match value("SILLOK_ISSUER") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let id = match value("SILLOK_CLIENT_ID") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let client_secret = match secret("SILLOK_CLIENT_SECRET_FILE") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let acr = match value("SILLOK_STRONG_ACR") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let provider = match Provider::new(issuer, id, client_secret, acr, &origin, client) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let chain = match secret("SILLOK_CHAIN_FILE") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let key = match secret("SILLOK_KEY_FILE") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let tls = match tls::server(server_mode, chain.as_bytes(), key.as_bytes()) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let assets = env::var_os("SILLOK_ASSETS").map(PathBuf::from);
    tracing::info!(server=?server_mode,issuer=?issuer_mode,"TLS 1.3 policy loaded");
    let push = match crate::push::dispatch::Providers::load() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(Settings {
        push,
        address,
        origin,
        provider,
        tls: Arc::new(tls),
        assets,
    })
}
