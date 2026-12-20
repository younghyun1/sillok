//! Optional Quinn transport using the same HTTP/3 WebTransport protocol as the browser.

use crate::{
    Error, Result,
    client::{self, User},
};
use sillok_wire::{authorization::valid, transfer::Notice};
use std::time::Duration;
use wtransport::{ClientConfig, Connection, Endpoint, RecvStream, endpoint::endpoint_side::Client};
use zeroize::Zeroizing;

/// Fit the tiny acknowledgement and HTTP/3 control streams without megabyte receive windows.
pub fn transport() -> quinn::TransportConfig {
    let mut config = quinn::TransportConfig::default();
    config
        .max_concurrent_bidi_streams(8u32.into())
        .max_concurrent_uni_streams(12u32.into())
        .stream_receive_window(32_768u32.into())
        .receive_window(131_072u32.into())
        .send_window(131_072)
        .datagram_receive_buffer_size(Some(8192))
        .datagram_send_buffer_size(8192)
        .keep_alive_interval(Some(Duration::from_secs(40)))
        .max_idle_timeout(Some(quinn::IdleTimeout::from(quinn::VarInt::from_u32(
            95_000,
        ))));
    config
}

/// Keep the endpoint alive for the stream lifetime. No authorization secret is in an HTTP/3 URL.
pub struct Events {
    _endpoint: Endpoint<Client>,
    connection: Connection,
    reader: RecvStream,
    buffer: Vec<u8>,
}

impl Events {
    /// Obtain a single-use short-lived ticket via the regular authenticated HTTPS session.
    pub async fn open(user: &User<'_>) -> Result<Self> {
        let Some(policy) = user.relay.tls.as_deref() else {
            return Err(Error::Rejected(501));
        };
        let token = match client::send::<String>(user.post("events/ticket", &()), 2048).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let ticket = Zeroizing::new(token);
        if !valid(&ticket) {
            return Err(Error::Integrity);
        }
        let mut tls = policy.clone();
        tls.alpn_protocols = vec![wtransport::tls::WEBTRANSPORT_ALPN.to_vec()];
        let config = ClientConfig::builder()
            .with_bind_default()
            .with_custom_tls_and_transport(tls, transport())
            .build();
        let endpoint = match Endpoint::client(config) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let url = user.relay.origin.api("events/quic");
        use wtransport::error::{ConnectingError, ConnectionError};
        let connection = match endpoint.connect(url.as_str()).await {
            Ok(value) => value,
            Err(ConnectingError::ConnectionError(ConnectionError::TimedOut)) => {
                return Err(Error::Rejected(504));
            }
            Err(ConnectingError::ConnectionError(
                ConnectionError::QuicProto(_) | ConnectionError::ConnectionClosed(_),
            )) => return Err(Error::Trust),
            Err(ConnectingError::SessionRejected) => return Err(Error::Revoked),
            Err(_) => return Err(Error::Rejected(503)),
        };
        let stream = match connection.open_bi().await {
            Ok(value) => value,
            Err(_) => return Err(Error::Rejected(503)),
        };
        let (mut send, reader) = match stream.await {
            Ok(value) => value,
            Err(_) => return Err(Error::Rejected(503)),
        };
        if send.write_all(ticket.as_bytes()).await.is_err() || send.finish().await.is_err() {
            return Err(Error::Rejected(503));
        }
        drop(ticket);
        Ok(Self {
            _endpoint: endpoint,
            connection,
            reader,
            buffer: Vec::with_capacity(256),
        })
    }

    /// Read-only connection statistics and authenticated handshake metadata for the protocol lab.
    pub fn metadata(&self) -> (quinn::ConnectionStats, Option<Box<dyn std::any::Any>>) {
        let link = self.connection.quic_connection();
        (link.stats(), link.handshake_data())
    }

    /// The ordered stream uses newline-delimited JSON. Partial frames survive async cancellation.
    pub async fn receive(&mut self) -> Result<Notice> {
        loop {
            if let Some(end) = self.buffer.iter().position(|b| *b == b'\n') {
                if end > 4096 {
                    return Err(Error::Limit);
                }
                let notice = match serde_json::from_slice(&self.buffer[..end]) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                self.buffer.drain(..=end);
                return Ok(notice);
            }
            if self.buffer.len() > 4096 {
                return Err(Error::Limit);
            }
            let mut bytes = [0; 1024];
            match self.reader.read(&mut bytes).await {
                Ok(Some(n)) if n > 0 => self.buffer.extend_from_slice(&bytes[..n]),
                _ => return Err(Error::Rejected(503)),
            }
        }
    }
}
