//! Optional HTTP/3 over UDP on the HTTPS port. Tickets are bound to one live login and consumed once.

use super::live::Feed;
use crate::{
    database::{connect, model::Principal, scope},
    error::{Error, Result},
    service::context::State as App,
};
use axum::{Json, extract::State};
use sillok_wire::authorization;
use std::{collections::HashMap, net::SocketAddr, sync::Arc};
use tokio::{
    sync::Mutex,
    task::JoinSet,
    time::{Duration, Instant, timeout},
};
use wtransport::{Connection, Endpoint, SendStream, ServerConfig, endpoint::IncomingSession};
use zeroize::Zeroizing;

/// A single-use ticket maps to an expiry and the issuing session digest.
type Outstanding = HashMap<[u8; 32], (Instant, [u8; 32])>;

/// Never store bearer values. A ticket grants a single read-only feed, never REST access.
#[derive(Default)]
pub struct Tickets(Mutex<Outstanding>);

/// This POST has the same cookie and origin checks as all other authenticated requests.
pub async fn issue(State(app): State<App>, actor: Principal) -> Result<Json<String>> {
    if !app.limits.allow(5, actor.device, 24) {
        return Err(Error::Busy);
    }
    let secret = match authorization::secret() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let hash = *blake3::hash(secret.as_bytes()).as_bytes();
    let now = Instant::now();
    let mut slots = app.tickets.0.lock().await;
    slots.retain(|_, (expires, _)| *expires > now);
    if slots.len() >= 512 {
        return Err(Error::Busy);
    }
    slots.insert(hash, (now + Duration::from_secs(30), actor.access));
    drop(slots);
    Ok(Json(secret))
}

/// Retry unvalidated UDP addresses before allocating handshake state. Drain sessions on shutdown.
pub async fn serve(app: App, address: SocketAddr, tls: Arc<rustls::ServerConfig>) -> Result<()> {
    let mut tls = (*tls).clone();
    tls.alpn_protocols = vec![wtransport::tls::WEBTRANSPORT_ALPN.to_vec()];
    let config = ServerConfig::builder()
        .with_bind_address(address)
        .with_custom_tls_and_transport(tls, sillok_link::quic::transport())
        .build();
    let endpoint = match Endpoint::server(config) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut sessions = JoinSet::new();
    loop {
        tokio::select! {
            incoming=endpoint.accept()=>{
                if !incoming.remote_address_validated(){incoming.retry();continue;}
                if sessions.len()>=512 || !app.limits.allow(6,incoming.remote_address().ip(),120){
                    incoming.refuse();
                    continue;
                }
                let app=app.clone();
                sessions.spawn(async move{
                    if let Err(error)=serve_one(app,incoming).await{
                        tracing::debug!(code=error.response().1,"QUIC session closed");
                    }
                });
            }
            joined=sessions.join_next(),if !sessions.is_empty()=>{
                if let Some(Err(error))=joined{
                    tracing::error!(error=%error,"QUIC session stopped");
                }
            }
        }
    }
}

/// Keep handshake and blocked-stream budgets independent of the durable HTTP API.
async fn serve_one(app: App, incoming: IncomingSession) -> Result<()> {
    let (connection, mut stream, mut feed) =
        match timeout(Duration::from_secs(12), authenticate(app, incoming)).await {
            Ok(Ok(value)) => value,
            Ok(Err(error)) => return Err(error),
            Err(_) => return Err(Error::Unavailable),
        };
    loop {
        let next = tokio::select! {
            _=connection.closed()=>return Ok(()),
            value=feed.next()=>value
        };
        let Some(notice) = next else {
            break;
        };
        let mut line = match serde_json::to_vec(&notice) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        line.push(b'\n');
        if !matches!(
            timeout(Duration::from_secs(8), stream.write_all(&line)).await,
            Ok(Ok(()))
        ) {
            return Err(Error::Unavailable);
        }
    }
    if !matches!(
        timeout(Duration::from_secs(8), stream.finish()).await,
        Ok(Ok(()))
    ) {
        return Err(Error::Unavailable);
    }
    Ok(())
}

/// Validate both HTTP/3 authority and browser Origin, then revalidate the principal on redemption.
async fn authenticate(
    app: App,
    incoming: IncomingSession,
) -> Result<(Connection, SendStream, Feed)> {
    let request = match incoming.await {
        Ok(value) => value,
        Err(_) => return Err(Error::Invalid),
    };
    if request.path() != "/v2/events/quic"
        || Some(request.authority()) != app.origin.as_str().strip_prefix("https://")
        || request
            .origin()
            .is_some_and(|origin| origin != app.origin.as_str())
    {
        request.forbidden().await;
        return Err(Error::Forbidden);
    }
    let connection = match request.accept().await {
        Ok(value) => value,
        Err(_) => return Err(Error::Unavailable),
    };
    let (stream, mut recv) = match connection.accept_bi().await {
        Ok(value) => value,
        Err(_) => return Err(Error::Unavailable),
    };
    let mut ticket = Zeroizing::new([0; 43]);
    if recv.read_exact(ticket.as_mut()).await.is_err() {
        return Err(Error::Unauthorized);
    }
    let hash = *blake3::hash(ticket.as_ref()).as_bytes();
    drop(ticket);
    let access = match app.tickets.0.lock().await.remove(&hash) {
        Some((deadline, access)) if deadline > Instant::now() => access,
        _ => return Err(Error::Unauthorized),
    };
    let mut db = match connect::acquire(&app.pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let actor = match scope::principal(&mut db, access).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    drop(db);
    let feed = match Feed::open(app, actor).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok((connection, stream, feed))
}
