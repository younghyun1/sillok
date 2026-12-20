//! TLS 1.3 for every controlled hop. Strict mode offers only hybrid key exchanges.

use crate::{Error, Result, route::Route};
use reqwest::{Client, redirect::Policy};
use rustls::{
    ClientConfig, RootCertStore, ServerConfig,
    crypto::{
        CryptoProvider,
        aws_lc_rs::{self, kx_group},
    },
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    version::TLS13,
};
use std::sync::Arc;
use std::time::Duration;

/// Compatibility still requires TLS 1.3 with certificate validation. Selection is explicit.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    Strict,
    Compatible,
}

/// Prefer the strongest supported hybrid group, then standardized hybrid 768 groups.
pub fn provider(mode: Mode) -> Arc<CryptoProvider> {
    let mut provider = aws_lc_rs::default_provider();
    let classical = std::mem::take(&mut provider.kx_groups);
    provider.kx_groups = vec![
        kx_group::SECP384R1MLKEM1024,
        kx_group::X25519MLKEM768,
        kx_group::SECP256R1MLKEM768,
    ];
    if mode == Mode::Compatible {
        for group in classical {
            if !provider
                .kx_groups
                .iter()
                .any(|existing| existing.name() == group.name())
            {
                provider.kx_groups.push(group);
            }
        }
    }
    Arc::new(provider)
}

/// A custom trust anchor replaces public roots, isolating a private service from public issuance.
pub fn client(mode: Mode, ca: Option<&[u8]>) -> Result<ClientConfig> {
    let mut roots = RootCertStore::empty();
    match ca {
        Some(pem) => {
            for certificate in CertificateDer::pem_slice_iter(pem) {
                let cert = match certificate {
                    Ok(value) => value,
                    Err(_) => return Err(Error::Trust),
                };
                match roots.add(cert) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
            }
            if roots.is_empty() {
                return Err(Error::Trust);
            }
        }
        None => roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned()),
    }
    let builder = match ClientConfig::builder_with_provider(provider(mode))
        .with_protocol_versions(&[&TLS13])
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut config = builder.with_root_certificates(roots).with_no_client_auth();
    config.enable_early_data = false;
    config.resumption = rustls::client::Resumption::disabled();
    Ok(config)
}

/// Never forward credentials on redirects or attach environment-defined HTTP proxies.
pub fn http(mode: Mode, ca: Option<&[u8]>) -> Result<Client> {
    pool(mode, ca, false, &Route::default())
}

/// SSE shares the Rustls and HTTP/2 pool with ordinary requests, which set individual timeouts.
pub(crate) fn multiplexed(mode: Mode, ca: Option<&[u8]>, route: &Route) -> Result<Client> {
    pool(mode, ca, true, route)
}

fn pool(mode: Mode, ca: Option<&[u8]>, live: bool, route: &Route) -> Result<Client> {
    let mut config = match client(mode, ca) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    let builder = Client::builder()
        .https_only(true)
        .redirect(Policy::none())
        .no_proxy()
        .tls_backend_preconfigured(config)
        .pool_max_idle_per_host(2)
        .connect_timeout(Duration::from_secs(8))
        .pool_idle_timeout(Duration::from_secs(75))
        .user_agent(concat!("Sillok/", env!("CARGO_PKG_VERSION")));
    let builder = match route.path() {
        #[cfg(unix)]
        Some(path) => builder.unix_socket(path).http2_prior_knowledge(),
        #[cfg(not(unix))]
        Some(_) => return Err(Error::Origin),
        None => builder,
    };
    let builder = if live {
        builder
    } else {
        builder.timeout(Duration::from_secs(35))
    };
    let client = match builder.build() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(client)
}

/// Configure a fixed server identity without TLS 1.2 or early data.
pub fn server(mode: Mode, chain: &[u8], key: &[u8]) -> Result<ServerConfig> {
    let mut certificates = Vec::new();
    for entry in CertificateDer::pem_slice_iter(chain) {
        match entry {
            Ok(value) => certificates.push(value),
            Err(_) => return Err(Error::Trust),
        }
    }
    let private = match PrivateKeyDer::from_pem_slice(key) {
        Ok(value) => value,
        Err(_) => return Err(Error::Trust),
    };
    let builder = match ServerConfig::builder_with_provider(provider(mode))
        .with_protocol_versions(&[&TLS13])
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut config = match builder
        .with_no_client_auth()
        .with_single_cert(certificates, private)
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    config.send_tls13_tickets = 0;
    config.max_early_data_size = 0;
    Ok(config)
}
