//! Request timings with route templates only. No URL, peer, principal, headers or bodies.

use crate::error::Diagnostic;
use axum::{
    extract::{MatchedPath, Request},
    http::Method,
    middleware::Next,
    response::Response,
};
use std::time::{Duration, Instant};
use tracing::Instrument;

/// An extension method may itself contain arbitrary client-controlled text.
fn method(value: &Method) -> &'static str {
    match *value {
        Method::GET => "GET",
        Method::POST => "POST",
        Method::DELETE => "DELETE",
        Method::HEAD => "HEAD",
        Method::OPTIONS => "OPTIONS",
        _ => "OTHER",
    }
}

/// Measure response construction only. Streaming body lifetime is unrelated to handler latency.
pub(super) async fn serve(request: Request, next: Next) -> Response {
    let started = Instant::now();
    let verb = method(request.method());
    let path = request.extensions().get::<MatchedPath>().cloned();
    async move {
        let response = next.run(request).await;
        let elapsed = started.elapsed();
        let route = match &path {
            Some(pattern) => pattern.as_str(),
            None => "fallback",
        };
        let status = response.status().as_u16();
        let elapsed_us = elapsed.as_micros() as u64;
        if response.status().is_server_error() || elapsed >= Duration::from_millis(500) {
            let diagnostic = response.extensions().get::<Diagnostic>();
            tracing::warn!(
                method = verb,
                route,
                status,
                elapsed_us,
                code = diagnostic.map(|item| item.code),
                kind = diagnostic.map(|item| item.kind),
                retryable = diagnostic.map(|item| item.retryable),
                "Slow or failed request"
            );
        } else {
            tracing::debug!(method = verb, route, status, elapsed_us, "Request handled");
        }
        response
    }
    .instrument(tracing::debug_span!("request"))
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_methods_never_enter_diagnostics() -> Result<(), axum::http::method::InvalidMethod>
    {
        let custom = match Method::from_bytes(b"PRIVATE") {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(method(&custom), "OTHER");
        assert_eq!(method(&Method::POST), "POST");
        Ok(())
    }
}
