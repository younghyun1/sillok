//! System browser callback listener. A single short-lived IPv4 loopback port, no credentials in argv.

use crate::{Error, Result};
use sillok_wire::authorization::{Pending, Start, Target, s256};
use std::net::Ipv4Addr;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::{Duration, timeout},
};
use url::Url;
use zeroize::Zeroizing;

/// The listener is dropped on lock, cancellation, timeout or the first valid callback.
pub struct Callback {
    listener: TcpListener,
    port: u16,
}

impl Callback {
    /// A fresh port and random state are allocated before opening a browser.
    pub async fn new(pending: &Pending) -> Result<(Self, Start)> {
        let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let address = match listener.local_addr() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let port = address.port();
        let start = Start {
            target: Target::Desktop,
            port,
            state: pending.state.clone(),
            challenge: s256(&pending.verifier),
            enrollment: None,
        };
        Ok((Self { listener, port }, start))
    }

    /// Permit browser preconnects without accepting an arbitrary number of connections.
    pub async fn receive(self, state: &str) -> Result<Zeroizing<String>> {
        match timeout(Duration::from_secs(300), self.accept(state)).await {
            Ok(value) => value,
            Err(_) => Err(Error::Authentication),
        }
    }

    async fn accept(&self, state: &str) -> Result<Zeroizing<String>> {
        for _ in 0..12 {
            let (mut stream, peer) = match self.listener.accept().await {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if !peer.ip().is_loopback() {
                continue;
            }
            if let Ok(Ok(code)) =
                timeout(Duration::from_secs(3), self.read(&mut stream, state)).await
            {
                return Ok(code);
            }
        }
        Err(Error::Authentication)
    }

    /// The endpoint returns only a static receipt, never a code, state, key or user-generated text.
    async fn read(&self, stream: &mut TcpStream, state: &str) -> Result<Zeroizing<String>> {
        let mut bytes = Zeroizing::new([0u8; 16384]);
        let mut len = 0;
        while len < bytes.len() {
            let n = match stream.read(&mut bytes[len..]).await {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if n == 0 {
                return Err(Error::InvalidCallback);
            }
            len += n;
            if bytes[..len].windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        let text = match std::str::from_utf8(&bytes[..len]) {
            Ok(value) => value,
            Err(_) => return Err(Error::InvalidCallback),
        };
        let code = match parse(text, self.port, state) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match stream.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'\r\n\r\nReturn to Sillok to finish signing in. You can close this tab.").await {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(code)
    }
}

/// The exact authority and one of each callback parameter are required.
fn parse(text: &str, port: u16, state: &str) -> Result<Zeroizing<String>> {
    let Some((request, _)) = text.split_once("\r\n\r\n") else {
        return Err(Error::InvalidCallback);
    };
    let mut lines = request.split("\r\n");
    let target = match lines
        .next()
        .and_then(|line| line.strip_prefix("GET "))
        .and_then(|line| line.strip_suffix(" HTTP/1.1"))
    {
        Some(value) if value.starts_with("/callback?") => value,
        _ => return Err(Error::InvalidCallback),
    };
    let host = format!("127.0.0.1:{port}");
    let mut hosts = lines
        .filter_map(|line| line.split_once(':'))
        .filter(|(name, _)| name.eq_ignore_ascii_case("host"));
    if !matches!(hosts.next(),Some((_,value)) if value.trim()==host) || hosts.next().is_some() {
        return Err(Error::InvalidCallback);
    }
    let url = match Url::parse(&format!("http://{host}{target}")) {
        Ok(value) => value,
        Err(_) => return Err(Error::InvalidCallback),
    };
    let mut seen = false;
    let mut code = None;
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "state" if !seen && value == state => seen = true,
            "code" if code.is_none() && !value.is_empty() && value.len() <= 4096 => {
                code = Some(Zeroizing::new(value.into_owned()))
            }
            _ => return Err(Error::InvalidCallback),
        }
    }
    match code {
        Some(value) if seen => Ok(value),
        _ => Err(Error::InvalidCallback),
    }
}
