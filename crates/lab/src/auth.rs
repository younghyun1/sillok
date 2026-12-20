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

/// Create a new invitation-bound account using the real browser protocol.
pub async fn login(
    relay: &Relay,
    pem: &str,
    subject: &str,
    actor: Uuid,
    device: &Device,
    invite: String,
) -> Result<(Session, crate::login::Factor)> {
    let pending = match Pending::new() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut start = Start {
        target: Target::Mobile,
        port: 0,
        state: pending.state.clone(),
        challenge: s256(&pending.verifier),
        enrollment: None,
    };
    match start.enroll(Some(&invite)) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match relay.begin(&start).await {
        Ok(_) => {}
        Err(error) => {
            return Err(anyhow::Error::new(error).context("starting device authorization"));
        }
    }
    let (code, factor) = match crate::login::enroll(relay, pem, &start.state, subject).await {
        Ok(value) => value,
        Err(error) => return Err(error.context("enrolling a synthetic account with TOTP")),
    };
    let request = match pending.finish(code, &start.state, device, actor, Some(invite)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let session = match relay.exchange(&request).await {
        Ok(value) => value,
        Err(error) => {
            return Err(anyhow::Error::new(error).context("exchanging the signed device proof"));
        }
    };
    if relay.exchange(&request).await.is_ok() {
        return Err(anyhow::anyhow!("reused authorization code"));
    }
    Ok((session, factor))
}

/// Record the actual TLS group and ensure that a classical-only connection fails.
pub async fn handshake(lab: &Lab) -> Result<String> {
    let pem = lab.pem.as_bytes().to_vec();
    let origin = lab.relay.origin.as_str().to_owned();

    match tokio::task::spawn_blocking(move || negotiate(&origin, &pem)).await {
        Ok(value) => value,
        Err(error) => Err(error.into()),
    }
}

fn negotiate(origin: &str, pem: &[u8]) -> Result<String> {
    use rustls::{ClientConfig, ClientConnection, pki_types::ServerName};
    use std::{net::TcpStream, sync::Arc, time::Duration};
    let Some(addr) = origin.strip_prefix("https://127.0.0.1:") else {
        return Err(anyhow::anyhow!("non-loopback lab origin"));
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
            return Err(anyhow::anyhow!("missing key exchange group"));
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
        return Err(anyhow::anyhow!(
            "strict TLS accepted a classical-only handshake"
        ));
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
/// Signed device possession alone cannot complete a password or passkey ceremony.
pub async fn reject_weak(lab: &Lab, invite: &str) -> Result<()> {
    let device = match Device::generate(Uuid::now_v7()) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let pending = match Pending::new() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut start = Start {
        target: Target::Mobile,
        port: 0,
        state: pending.state.clone(),
        challenge: s256(&pending.verifier),
        enrollment: None,
    };
    match start.enroll(Some(invite)) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match lab.relay.begin(&start).await {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let code = match sillok_wire::authorization::secret() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let request = match pending.finish(
        code,
        &start.state,
        &device,
        Uuid::now_v7(),
        Some(invite.to_owned()),
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match lab.relay.exchange(&request).await {
        Err(sillok_link::Error::Authentication) => Ok(()),
        _ => Err(anyhow::anyhow!(
            "missing account proof was not rejected as an authentication failure"
        )),
    }
}
