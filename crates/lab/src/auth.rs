//! Verify real HTTPS authorization exchanges and strict hybrid handshakes against the disposable relay.

use crate::{Result, server::Lab};
use sillok_link::{
    client::Relay,
    tls::{self, Mode},
};
use sillok_wire::{
    account::Session,
    authorization::{Pending, Start, Target, s256},
    device::Device,
};
use uuid::Uuid;

/// An exchange still requires device signatures, enrollment and an exact MFA context.
pub async fn login(
    relay: &Relay,
    subject: &str,
    actor: Uuid,
    device: &Device,
    invite: Option<String>,
) -> Result<Session> {
    let pending = match Pending::new() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let start = Start {
        target: Target::Mobile,
        port: 0,
        state: pending.state.clone(),
        challenge: s256(&pending.verifier),
    };
    let url = match relay.begin(&start).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let url = match url::Url::parse(&url) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if url.origin().ascii_serialization() != relay.origin.as_str()
        || !url
            .query_pairs()
            .any(|(name, v)| name == "code_challenge" && v == start.challenge)
    {
        return Err("incorrect issuer or PKCE challenge".into());
    }
    let code = format!("{subject}.{}", start.challenge);
    let request = match pending.finish(code, &start.state, device, actor, invite) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let session = match relay.exchange(&request).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if relay.exchange(&request).await.is_ok() {
        return Err("reused authorization code".into());
    }
    Ok(session)
}

/// Record the actual TLS group and ensure that a classical-only connection fails.
pub async fn handshake(lab: &Lab) -> Result<String> {
    let pem = lab.pem.as_bytes().to_vec();
    let origin = lab.relay.origin.as_str().to_owned();
    let result = match tokio::task::spawn_blocking(move || negotiate(&origin, &pem)).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    result
}

fn negotiate(origin: &str, pem: &[u8]) -> Result<String> {
    use rustls::{ClientConfig, ClientConnection, pki_types::ServerName};
    use std::{net::TcpStream, sync::Arc, time::Duration};
    let Some(addr) = origin.strip_prefix("https://127.0.0.1:") else {
        return Err("non-loopback lab origin".into());
    };
    let port = match addr.parse::<u16>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let open = |config: ClientConfig| -> Result<String> {
        let mut tcp = match TcpStream::connect(("127.0.0.1", port)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match tcp.set_read_timeout(Some(Duration::from_secs(3))) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let host = match ServerName::try_from("127.0.0.1") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut client = match ClientConnection::new(Arc::new(config), host) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match client.complete_io(&mut tcp) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let Some(group) = client.negotiated_key_exchange_group() else {
            return Err("missing key exchange group".into());
        };
        Ok(format!("{:?}", group.name()))
    };
    let strict = match tls::client(Mode::Strict, Some(pem)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let group = match open(strict) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let compatible = match classical(pem) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if open(compatible).is_ok() {
        return Err("strict TLS accepted a classical-only handshake".into());
    }
    Ok(group)
}

/// One classical-only fixture for verifying the same strict policy on TCP and UDP.
pub(super) fn classical(pem: &[u8]) -> Result<rustls::ClientConfig> {
    use rustls::{
        ClientConfig, RootCertStore,
        pki_types::{CertificateDer, pem::PemObject},
    };
    use std::sync::Arc;
    let mut provider = rustls::crypto::aws_lc_rs::default_provider();
    provider.kx_groups = vec![rustls::crypto::aws_lc_rs::kx_group::X25519];
    let mut roots = RootCertStore::empty();
    let cert = match CertificateDer::from_pem_slice(pem) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match roots.add(cert) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let builder = match ClientConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&rustls::version::TLS13])
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(builder.with_root_certificates(roots).with_no_client_auth())
}
/// Insufficient authentication context must fail without spending the invitation.
pub async fn reject_weak(lab: &Lab, code: &str) -> Result<()> {
    let unknown = match Device::generate(Uuid::now_v7()) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if login(
        &lab.relay,
        "weak",
        Uuid::now_v7(),
        &unknown,
        Some(code.to_owned()),
    )
    .await
    .is_ok()
    {
        return Err("issuer context below the configured MFA level was accepted".into());
    }
    Ok(())
}
