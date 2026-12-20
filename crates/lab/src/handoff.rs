//! Native Quinn path migration on a disposable loopback endpoint. No radio or battery claims.
use crate::{Result, auth, metrics::Distribution};
use quinn::{
    Connection, Endpoint,
    crypto::rustls::{HandshakeData, QuicClientConfig, QuicServerConfig},
};
use sillok_link::{
    quic::transport,
    tls::{self, Mode},
};
use std::{
    net::{Ipv4Addr, SocketAddr, UdpSocket},
    sync::Arc,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const ALPN: &[u8] = b"sillok-lab";

/// Use the same provider, transport windows and group policy as the application.
fn client(mut config: rustls::ClientConfig) -> Result<Endpoint> {
    config.alpn_protocols = vec![ALPN.to_vec()];
    let crypto = match QuicClientConfig::try_from(config) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut config = quinn::ClientConfig::new(Arc::new(crypto));
    config.transport_config(Arc::new(transport()));
    let mut endpoint = match Endpoint::client((Ipv4Addr::LOCALHOST, 0).into()) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    endpoint.set_default_client_config(config);
    Ok(endpoint)
}

/// Exercise the actual strict handshake before repeatedly changing the local UDP port.
pub async fn run() -> Result<()> {
    let pair = match rcgen::generate_simple_self_signed(vec!["localhost".into()]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let pem = pair.cert.pem();
    let key = Zeroizing::new(pair.signing_key.serialize_pem());
    let mut config = match tls::server(Mode::Strict, pem.as_bytes(), key.as_bytes()) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    drop(key);
    config.alpn_protocols = vec![ALPN.to_vec()];
    let crypto = match QuicServerConfig::try_from(config) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut config = quinn::ServerConfig::with_crypto(Arc::new(crypto));
    config.transport_config(Arc::new(transport()));
    let server = match Endpoint::server(config, (Ipv4Addr::LOCALHOST, 0).into()) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let addr = match server.local_addr() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let negative = match auth::classical(pem.as_bytes()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let denied = match client(negative) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let failed =
        match tokio::time::timeout(Duration::from_secs(5), open(&denied, &server, addr)).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
    if failed.is_ok() {
        return Err(anyhow::anyhow!(
            "strict QUIC accepted a classical-only handshake"
        ));
    }
    drop(denied);
    let strict = match tls::client(Mode::Strict, Some(pem.as_bytes())) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let endpoint = match client(strict) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let pair =
        match tokio::time::timeout(Duration::from_secs(5), open(&endpoint, &server, addr)).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
    let (source, sink) = match pair {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Some(info) = source.handshake_data() else {
        return Err(anyhow::anyhow!("missing QUIC group"));
    };
    let group = match info.downcast::<HandshakeData>() {
        Ok(data) => data.negotiated_key_exchange_group,
        Err(_) => return Err(anyhow::anyhow!("unexpected handshake implementation")),
    };
    if !tls::provider(Mode::Strict)
        .kx_groups
        .iter()
        .any(|kx| kx.name() == group)
    {
        return Err(anyhow::anyhow!("incompatible QUIC group"));
    }
    match round(&source, &sink, 0).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let identity = sink.stable_id();
    let mut samples = Vec::with_capacity(20);
    for seq in 1..=20 {
        let before = sink.remote_address();
        let udp = match UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match udp.set_nonblocking(true) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let after = match udp.local_addr() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let start = Instant::now();
        match endpoint.rebind(udp) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match round(&source, &sink, seq).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if sink.stable_id() != identity || sink.remote_address() != after || before == after {
            return Err(anyhow::anyhow!(
                "connection did not migrate to the new UDP endpoint"
            ));
        }
        samples.push(start.elapsed().as_micros() as u64);
        tokio::time::sleep(Duration::from_millis(75)).await;
    }
    let results = serde_json::json!({"scenario":"quinn_loopback_port_rebind","radio_handoff":null,
        "group":format!("{group:?}"),"classical_refused":true,"rebind_to_echo_us":Distribution::report(samples)});
    println!("{results}");
    Ok(())
}

/// Drive both sides concurrently even for a refused TLS handshake.
async fn open(
    local: &Endpoint,
    server: &Endpoint,
    addr: SocketAddr,
) -> Result<(Connection, Connection)> {
    let connect = match local.connect(addr, "localhost") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let accept = async {
        let Some(incoming) = server.accept().await else {
            return Err(anyhow::anyhow!("lab endpoint closed"));
        };
        let link = match incoming.await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Result::<Connection>::Ok(link)
    };
    let (first, second) = tokio::join!(connect, accept);
    let first = match first {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let second = match second {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok((first, second))
}

/// One-byte sequence challenge. A sent packet alone does not demonstrate working migration.
async fn round(source: &Connection, sink: &Connection, seq: u8) -> Result<()> {
    let send = async {
        let (mut write, mut read) = match source.open_bi().await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match write.write_all(&[seq]).await {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match write.finish() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let echo = match read.read_to_end(1).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if echo != [seq] {
            return Err(anyhow::anyhow!("unexpected migration response"));
        }
        Result::<()>::Ok(())
    };
    let receive = async {
        let (mut write, mut read) = match sink.accept_bi().await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let content = match read.read_to_end(1).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match write.write_all(&content).await {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match write.finish() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Result::<()>::Ok(())
    };
    let result = match tokio::time::timeout(Duration::from_secs(5), async {
        tokio::try_join!(send, receive)
    })
    .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match result {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(())
}
