//! Warm requests over a reused TLS connection. No database, files, service worker or response cache.
use crate::{Result, metrics::Distribution};
use axum::{
    Router,
    body::{Body, Bytes},
    extract::ConnectInfo,
    routing::get,
};
use axum_server::{
    Handle,
    tls_rustls::{RustlsConfig, from_tcp_rustls},
};
use reqwest::{Client, Version};
use serde::Serialize;
use sillok_link::tls::{self, Mode};
use std::{
    convert::Infallible,
    net::{Ipv4Addr, SocketAddr, TcpListener},
    sync::Arc,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

#[derive(Serialize)]
struct Timings {
    protocol: &'static str,
    tcp_nodelay: bool,
    headers_us: Distribution,
    first_byte_us: Distribution,
    complete_us: Distribution,
}

/// Send two tiny pieces from memory, allowing the executor to flush the first one independently.
async fn response(
    ConnectInfo(address): ConnectInfo<SocketAddr>,
) -> ([(&'static str, String); 1], Body) {
    let stream = futures_util::stream::unfold(0u8, |index| async move {
        let data = match index {
            0 => b"event: changed\n".as_slice(),
            1 => {
                tokio::task::yield_now().await;
                b"data: {}\n\n".as_slice()
            }
            _ => return None,
        };
        Some((Ok::<_, Infallible>(Bytes::from_static(data)), index + 1))
    });
    (
        [("x-lab-peer", address.to_string())],
        Body::from_stream(stream),
    )
}

/// ALPN is restricted for this sample. Refuse a protocol switch or a second TCP connection.
async fn sample(
    addr: SocketAddr,
    pem: &str,
    h2: bool,
    no_delay: bool,
    count: u16,
) -> Result<Timings> {
    let mut tls = match tls::client(Mode::Strict, Some(pem.as_bytes())) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (protocol, expected) = if h2 {
        ("h2", Version::HTTP_2)
    } else {
        ("http/1.1", Version::HTTP_11)
    };
    tls.alpn_protocols = vec![protocol.as_bytes().to_vec()];
    let builder = Client::builder()
        .tls_backend_preconfigured(tls)
        .https_only(true)
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .pool_max_idle_per_host(1);
    let builder = if h2 {
        builder.http2_prior_knowledge()
    } else {
        builder.http1_only()
    };
    let client = match builder.build() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let url = format!("https://{addr}/tiny");
    let mut peer = None;
    let mut headers = Vec::new();
    let mut first = Vec::new();
    let mut complete = Vec::new();
    for index in 0..count + 3 {
        // Draining an HTTP/1.1 chunked body can finish before Hyper returns the socket
        // to the pool. Give the connection driver a turn outside the timed interval.
        tokio::time::sleep(Duration::from_millis(1)).await;
        let start = Instant::now();
        let mut answer = match client.get(&url).send().await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let head = start.elapsed().as_micros() as u64;
        if answer.version() != expected || !answer.status().is_success() {
            return Err(anyhow::anyhow!("HTTP version or status mismatch"));
        }
        let Some(connection) = answer.headers().get("x-lab-peer") else {
            return Err(anyhow::anyhow!("no peer"));
        };
        match &peer {
            None => peer = Some(connection.clone()),
            Some(old) if old != connection => {
                return Err(anyhow::anyhow!(
                    "unexpected {protocol} reconnection on request {index}"
                ));
            }
            Some(_) => {}
        }
        let mut body = Vec::with_capacity(48);
        let mut initial = None;
        loop {
            let frame = match answer.chunk().await {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let Some(frame) = frame else {
                break;
            };
            if !frame.is_empty() && initial.is_none() {
                initial = Some(start.elapsed().as_micros() as u64);
            }
            if body.len() + frame.len() > 64 {
                return Err(anyhow::anyhow!("unexpected response"));
            }
            body.extend_from_slice(&frame);
        }
        let elapsed = start.elapsed().as_micros() as u64;
        if body != b"event: changed\ndata: {}\n\n" {
            return Err(anyhow::anyhow!("invalid response"));
        }
        let Some(initial) = initial else {
            return Err(anyhow::anyhow!("missing payload"));
        };
        if index >= 3 {
            headers.push(head);
            first.push(initial);
            complete.push(elapsed);
        }
    }
    Ok(Timings {
        protocol,
        tcp_nodelay: no_delay,
        headers_us: Distribution::report(headers),
        first_byte_us: Distribution::report(first),
        complete_us: Distribution::report(complete),
    })
}

/// Both variants retain the same strict Rustls acceptor. Only the inner TCP policy changes.
async fn pair(
    server: Arc<rustls::ServerConfig>,
    pem: &str,
    no_delay: bool,
    count: u16,
) -> Result<Vec<Timings>> {
    let socket = match TcpListener::bind((Ipv4Addr::LOCALHOST, 0)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match socket.set_nonblocking(true) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let addr = match socket.local_addr() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let routes = Router::new()
        .route("/tiny", get(response))
        .into_make_service_with_connect_info::<SocketAddr>();
    let http = match from_tcp_rustls(socket, RustlsConfig::from_config(server)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let handle = Handle::new();
    let service = http.handle(handle.clone());
    let task = if no_delay {
        tokio::spawn(
            service
                .map(sillok_relay::service::run::no_delay)
                .serve(routes),
        )
    } else {
        tokio::spawn(service.serve(routes))
    };
    let result = async {
        let h1 = match sample(addr, pem, false, no_delay, count).await {
            Ok(value) => value,
            Err(error) => {
                return Err(error.context(format!("HTTP/1.1 with TCP_NODELAY={no_delay}")));
            }
        };
        let h2 = match sample(addr, pem, true, no_delay, count).await {
            Ok(value) => value,
            Err(error) => return Err(error.context(format!("HTTP/2 with TCP_NODELAY={no_delay}"))),
        };
        Ok(vec![h1, h2])
    }
    .await;
    handle.shutdown();
    let done = match task.await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match done {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    result
}

/// Reuse a single ephemeral certificate across both server variants. No local trust store changes.
pub async fn compare(count: u16) -> Result<()> {
    let cert = match rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let pem = cert.cert.pem();
    let key = Zeroizing::new(cert.signing_key.serialize_pem());
    let server = match tls::server(Mode::Strict, pem.as_bytes(), key.as_bytes()) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    drop(key);
    let server = Arc::new(server);
    let mut reports = match pair(server.clone(), &pem, false, count).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut quick = match pair(server, &pem, true, count).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    reports.append(&mut quick);
    let output = match serde_json::to_string(&reports) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    println!("{output}");
    Ok(())
}
