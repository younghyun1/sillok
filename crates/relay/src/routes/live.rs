//! Lossy, authenticated high-water hints. Every reconnect starts with durable cursor reads.

use crate::{
    database::{model::Principal, streams},
    error::{Error, Result},
    service::context::{State as App, Wake},
};
use axum::{
    extract::{
        State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    response::Response,
};
use jiff::Timestamp;
use sillok_wire::transfer::Notice;
use std::collections::BTreeSet;
use tokio::{
    sync::broadcast,
    time::{self, Duration, Instant},
};
use uuid::Uuid;

/// Subscribe before reading stream heads. The client begins catch-up only after Ready.
pub async fn subscribe(
    State(app): State<App>,
    actor: Principal,
    ws: WebSocketUpgrade,
) -> Result<Response> {
    if !app.limits.allow(4, actor.device, 24) {
        return Err(Error::Busy);
    }
    let rx = app.hints.subscribe();
    Ok(ws
        .max_message_size(4096)
        .max_frame_size(4096)
        .write_buffer_size(4096)
        .max_write_buffer_size(32768)
        .on_upgrade(move |socket| async move {
            let _permit = match app.sockets.try_acquire() {
                Ok(value) => value,
                Err(_) => return,
            };
            if let Err(error) = serve(socket, &app, actor, rx).await {
                tracing::debug!(code = error.response().1, "Event channel closed");
            }
        }))
}

/// Socket buffers and send time are bounded. Slow clients resume from the database.
async fn send(socket: &mut WebSocket, message: Message) -> Result<()> {
    match time::timeout(Duration::from_secs(8), socket.send(message)).await {
        Ok(Ok(())) => Ok(()),
        _ => Err(Error::Unavailable),
    }
}

/// Emit only opaque identifiers, generation and positions.
async fn emit(socket: &mut WebSocket, notice: Notice) -> Result<()> {
    let text = match serde_json::to_string(&notice) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    send(socket, Message::Text(text.into())).await
}

/// Ignore hints outside the authorized set. Never disclose a revoked stream after a membership change.
async fn handle(
    app: &App,
    actor: Principal,
    known: &BTreeSet<Uuid>,
    socket: &mut WebSocket,
    wake: Wake,
) -> Result<bool> {
    match wake {
        Wake::Change(hint) if known.contains(&hint.stream) => {
            let current = match streams::list(&app.pool, actor, Some(hint.stream)).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if current.first().is_none_or(|entry| !entry.accepted) {
                return Ok(false);
            }
            match emit(socket, Notice::Changed(hint)).await {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        Wake::Roster(stream) if known.contains(&stream) => return Ok(false),
        Wake::Device(device) if device == actor.device => return Ok(false),
        Wake::Session(login) if login == actor.login => return Ok(false),
        Wake::All => return Ok(false),
        _ => {}
    }
    Ok(true)
}

/// Pings detect dead peers without task reads. Token expiry and revocations close the channel.
async fn serve(
    mut socket: WebSocket,
    app: &App,
    actor: Principal,
    mut events: broadcast::Receiver<Wake>,
) -> Result<()> {
    let heads = match streams::list(&app.pool, actor, None).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let known: BTreeSet<_> = heads.into_iter().map(|h| h.scope.stream).collect();
    match emit(&mut socket, Notice::Ready).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let ttl = actor
        .expires
        .as_millisecond()
        .saturating_sub(Timestamp::now().as_millisecond())
        .max(0);
    let deadline = Instant::now() + Duration::from_millis(ttl as u64);
    let mut heartbeat = time::interval_at(
        Instant::now() + Duration::from_secs(40),
        Duration::from_secs(40),
    );
    heartbeat.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let mut outstanding = false;
    loop {
        tokio::select! {
            _=time::sleep_until(deadline)=>{
                match emit(&mut socket,Notice::Expired).await {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                return Ok(());
            }
            _=heartbeat.tick()=>{
                if outstanding{return Ok(());}
                match send(&mut socket,Message::Ping(Vec::new().into())).await {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                outstanding=true;
            }
            event=events.recv()=>{
                let keep=match event{
                    Ok(wake)=>match handle(app,actor,&known,&mut socket,wake).await{
                        Ok(value)=>value,Err(error)=>return Err(error)
                    },
                    Err(_)=>false
                };
                if !keep{
                    match emit(&mut socket,Notice::Reconcile).await {
                        Ok(_) => {}
                        Err(error) => return Err(error),
                    }
                    return Ok(());
                }
            }
            message=socket.recv()=>match message{
                Some(Ok(Message::Pong(_)))=>outstanding=false,
                Some(Ok(Message::Ping(_)))=>{},
                _=>return Ok(())
            }
        }
    }
}
