//! Closed versioned API with bounded inputs and optional same-origin PWA assets.

use super::{archives, auth, directory, live};
use crate::{
    error::{Error, Result},
    repository::session::Sessions,
    service::{
        context::State as App,
        limit::{Peer, Traffic},
    },
};
use axum::{
    Router,
    extract::{ConnectInfo, DefaultBodyLimit, Request, State},
    http::{HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::Response,
    routing::{delete, get, post},
};
use sillok_wire::{OBJECT_LIMIT, PAGE_LIMIT, membership::SNAPSHOT_LIMIT};
use std::{path::PathBuf, sync::atomic::Ordering, time::Duration};
use tower_http::{services::ServeDir, timeout::TimeoutLayer};

/// Keep large migration records and membership snapshots off the ordinary route.
pub fn build(
    app: App,
    assets: Option<PathBuf>,
    listeners: &crate::service::listeners::Bound,
) -> Router {
    let small = Router::new()
        .route("/auth/begin", post(auth::begin))
        .route("/auth/step", post(super::identity::step))
        .route("/auth/exchange", post(auth::complete))
        .route("/auth/refresh", post(auth::renew))
        .route("/auth/logout", post(auth::logout))
        .route("/accounts/invite", post(directory::invite))
        .route("/devices", get(directory::inventory))
        .route("/devices/contact", post(directory::contact))
        .route("/devices/{device}", delete(directory::revoke))
        .route("/streams", get(archives::heads).post(archives::create))
        .route("/streams/{id}/epochs/{epoch}", get(archives::admission))
        .route("/streams/{id}/recovery", get(archives::recovery))
        .route("/streams/{id}/ack", post(archives::acknowledge))
        .route("/invitations/accept", post(archives::accept))
        .route("/events", get(live::subscribe))
        .route(
            "/push",
            get(crate::push::routes::capabilities).post(crate::push::routes::register),
        )
        .layer(DefaultBodyLimit::max(64 * 1024));
    // An HTTPS proxy can reach a socket-only server, but it cannot carry a UDP session.
    #[cfg(feature = "quic")]
    let small = if listeners.address().is_some() {
        small.route("/events/ticket", post(super::quic::issue))
    } else {
        small
    };
    #[cfg(not(feature = "quic"))]
    let _ = listeners;
    let api = small
        .route(
            "/streams/{id}/changes",
            get(archives::page)
                .post(archives::changes)
                .layer(DefaultBodyLimit::max(PAGE_LIMIT)),
        )
        .route(
            "/streams/{id}/object",
            post(archives::object).layer(DefaultBodyLimit::max(OBJECT_LIMIT)),
        )
        .route(
            "/streams/{id}/rotate",
            post(archives::rotate).layer(DefaultBodyLimit::max(SNAPSHOT_LIMIT + 4 * 1024 * 1024)),
        )
        .layer(middleware::from_fn_with_state(app.clone(), admit));
    let mut router = Router::new()
        .nest("/v2", api)
        .route("/health/live", get(|| async { StatusCode::NO_CONTENT }))
        .route("/health/ready", get(ready))
        .route("/health/events", get(status));
    if let Some(path) = assets {
        router =
            router.fallback_service(ServeDir::new(path).precompressed_br().precompressed_gzip());
    }
    router
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            Duration::from_secs(40),
        ))
        .layer(middleware::from_fn(harden))
        .with_state(app)
}

/// Rate-limit the actual socket peer. Never trust arbitrary forwarding headers.
async fn admit(State(app): State<App>, request: Request, next: Next) -> Result<Response> {
    if !app.ready.load(Ordering::Acquire) {
        return Err(Error::Unavailable);
    }
    if !super::input::unambiguous(request.headers()) {
        return Err(Error::Invalid);
    }
    let raw = request
        .headers()
        .get(header::HOST)
        .and_then(|host| match host.to_str() {
            Ok(value) => Some(value),
            Err(_) => None,
        });
    let host = raw.or_else(|| request.uri().authority().map(|value| value.as_str()));
    if host != app.origin.as_str().strip_prefix("https://") {
        return Err(Error::Forbidden);
    }
    let address = match request.extensions().get::<ConnectInfo<Peer>>() {
        Some(value) => value.0,
        None => return Err(Error::Invalid),
    };
    let traffic = if request.uri().path().contains("/auth/") {
        Traffic::Authentication
    } else {
        Traffic::Request
    };
    if !app.limits.allow(traffic, address) {
        return Err(Error::Busy);
    }
    let weight = if request.uri().path().ends_with("/rotate") {
        24
    } else if request.uri().path().contains("/epochs/") {
        16
    } else {
        1
    };
    let _permit = match app.reads.try_acquire_many(weight) {
        Ok(value) => value,
        Err(_) => return Err(Error::Busy),
    };
    Ok(next.run(request).await)
}

/// Never cache credential or archive responses. Restrict scripts and background workers to this origin.
async fn harden(request: Request, next: Next) -> Response {
    // The bundle uses content hashes under /assets/. Keep entry points and sign-in pages fresh.
    let hashed = request.uri().path().starts_with("/assets/");
    let sign_in = request.uri().path().starts_with("/signin/");
    let private =
        sign_in || request.uri().path().starts_with("/v2/") || request.uri().query().is_some();
    let mut response = super::observe::serve(request, next).await;
    let immutable = hashed && response.status() == StatusCode::OK;
    let headers = response.headers_mut();
    if private {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    } else if immutable {
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("public, max-age=31536000, immutable"),
        );
    }
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    headers.insert(
        "strict-transport-security",
        HeaderValue::from_static("max-age=31536000"),
    );
    headers.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    headers.insert("content-security-policy",HeaderValue::from_static(
        "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self'; font-src 'self'; connect-src 'self'; worker-src 'self'; manifest-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'"));
    if sign_in {
        headers.insert(
            "cross-origin-opener-policy",
            HeaderValue::from_static("same-origin"),
        );
        headers.insert("permissions-policy",HeaderValue::from_static("publickey-credentials-get=(self), publickey-credentials-create=(self), camera=(), microphone=(), geolocation=()"));
        headers.insert("content-security-policy",HeaderValue::from_static(
            "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; font-src 'self'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'"));
    }
    response
}

/// A healthy process need not be ready to serve scoped database reads.
async fn ready(State(app): State<App>) -> Result<StatusCode> {
    match app.store.ready().await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    status(State(app)).await
}

/// Losing the publisher lease makes the entire instance unready.
async fn status(State(app): State<App>) -> Result<StatusCode> {
    if app.ready.load(Ordering::Acquire) {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(Error::Unavailable)
    }
}
