//! The optional Quinn handshake group field is enabled only by the measurement binary.
use crate::{Result, auth, server::Lab};
use serde::Serialize;
use sillok_link::{
    live::{Live, Transport},
    tls::{self, Mode},
};
use sillok_wire::device::Device;
use std::time::Instant;
use uuid::Uuid;

#[derive(Serialize)]
pub struct Metadata {
    group: String,
    sent: u64,
    received: u64,
    bytes_out: u64,
    bytes_in: u64,
    lost: u64,
}

/// Read the negotiated group from Rustls after the HTTP/3 CONNECT succeeds.
pub fn metadata(live: &Live) -> Result<Option<Metadata>> {
    let Live::Quic(quic) = live else {
        return Ok(None);
    };
    let (stats, handshake) = quic.metadata();
    let Some(data) = handshake else {
        return Err(anyhow::anyhow!("no authenticated QUIC metadata"));
    };
    let data = match data.downcast::<quinn::crypto::rustls::HandshakeData>() {
        Ok(value) => value,
        Err(_) => return Err(anyhow::anyhow!("unexpected QUIC crypto provider")),
    };
    let group = data.negotiated_key_exchange_group;
    if data.protocol.as_deref() != Some(&b"h3"[..])
        || !tls::provider(Mode::Strict)
            .kx_groups
            .iter()
            .any(|kx| kx.name() == group)
    {
        return Err(anyhow::anyhow!("unexpected WebTransport TLS policy"));
    }
    Ok(Some(Metadata {
        group: format!("{group:?}"),
        sent: stats.udp_tx.datagrams,
        received: stats.udp_rx.datagrams,
        bytes_out: stats.udp_tx.bytes,
        bytes_in: stats.udp_rx.bytes,
        lost: stats.path.lost_packets,
    }))
}

/// A silent UDP path should leave the ordinary authenticated HTTP pool usable.
pub async fn blocked(lab: &Lab) -> Result<()> {
    let group = match auth::handshake(lab).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let code = match lab.bootstrap().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let device = match Device::generate(Uuid::now_v7()) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (session, _) =
        match auth::login(&lab.relay, &lab.pem, "a", Uuid::now_v7(), &device, code).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
    let user = lab.relay.user(&session);
    let start = Instant::now();
    let stream = match user.preferred(Transport::Quic).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let heads = match user.heads().await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let elapsed = start.elapsed().as_micros();
    if stream.transport() != Transport::Sse || !heads.is_empty() || elapsed > 6_000_000 {
        return Err(anyhow::anyhow!(
            "UDP outage failed to recover on HTTP/2 within six seconds"
        ));
    }
    drop(stream);
    match user.logout().await {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    println!(
        "{}",
        serde_json::json!({"blocked_udp":true,"active":"sse","group":group,"current_us":elapsed})
    );
    Ok(())
}
