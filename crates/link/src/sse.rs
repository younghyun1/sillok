//! Incremental UTF-8 event framing for Sillok's single JSON data line per HTTP/2 event.

use crate::{
    Error, Result,
    client::{self, User},
    io,
};
use bytes::Bytes;
use reqwest::{Response, Version, header};
use sillok_wire::transfer::Notice;
use tokio::time::{Duration, timeout};

pub struct Events {
    response: Response,
    pending: Bytes,
    parser: Parser,
}

impl Events {
    /// This request shares the same HTTP/2 connection pool, credentials and trust policy as REST.
    pub async fn open(user: &User<'_>) -> Result<Self> {
        let request = user
            .get("events")
            .header(header::ACCEPT, "text/event-stream")
            .header(header::CACHE_CONTROL, "no-cache");
        let response = match client::open(request).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match io::check(response.status()) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if response.version() != Version::HTTP_2
            || !response
                .headers()
                .get(header::CONTENT_TYPE)
                .is_some_and(|v| v == "text/event-stream")
        {
            return Err(Error::Integrity);
        }
        Ok(Self {
            response,
            pending: Bytes::new(),
            parser: Parser::default(),
        })
    }

    /// Comments reset the transport deadline without waking the synchronization engine.
    pub async fn receive(&mut self) -> Result<Notice> {
        loop {
            if self.pending.is_empty() {
                self.pending = match timeout(Duration::from_secs(95), self.response.chunk()).await {
                    Ok(Ok(Some(chunk))) => chunk,
                    _ => return Err(Error::Rejected(503)),
                };
            }
            let next = match self.parser.push(&mut self.pending) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if let Some(event) = next {
                return Ok(event);
            }
        }
    }
}

/// Preserve an incomplete line and its pending data across cancellations and HTTP chunk boundaries.
#[derive(Default)]
pub struct Parser {
    line: Vec<u8>,
    data: Option<Notice>,
}

impl Parser {
    /// Consume through one complete notice. The caller retains any remaining bytes.
    pub fn push(&mut self, chunk: &mut Bytes) -> Result<Option<Notice>> {
        while !chunk.is_empty() {
            let size = match chunk.iter().position(|b| *b == b'\n') {
                Some(n) => n + 1,
                None => chunk.len(),
            };
            if self.line.len().saturating_add(size) > 4096 {
                return Err(Error::Limit);
            }
            self.line.extend_from_slice(&chunk.split_to(size));
            if self.line.last() != Some(&b'\n') {
                break;
            }
            self.line.pop();
            if self.line.last() == Some(&b'\r') {
                self.line.pop();
            }
            if self.line.is_empty() {
                if self.data.is_some() {
                    return Ok(self.data.take());
                }
            } else if let Some(raw) = self.line.strip_prefix(b"data:") {
                if self.data.is_some() {
                    return Err(Error::Integrity);
                }
                let event = match serde_json::from_slice(raw) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                self.data = Some(event);
            } else if !self.line.starts_with(b":") {
                return Err(Error::Integrity);
            }
            self.line.clear();
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_and_arbitrary_framing() -> Result<()> {
        let mut parser = Parser::default();
        let events =
            b": alive\n\ndata: {\"type\":\"ready\"}\r\n\r\ndata: {\"type\":\"expired\"}\n\n";
        let mut count = 0;
        for byte in events {
            let next = match parser.push(&mut Bytes::copy_from_slice(&[*byte])) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            match next {
                Some(Notice::Ready) if count == 0 => count += 1,
                Some(Notice::Expired) if count == 1 => count += 1,
                Some(_) => return Err(Error::Integrity),
                None => {}
            }
        }
        assert_eq!(count, 2);
        assert!(matches!(
            parser.push(&mut Bytes::from(vec![0; 4097])),
            Err(Error::Limit)
        ));
        Ok(())
    }
}
