//! Hold a real stream row so the last HTTP/2 acknowledgement straddles relay shutdown.
use super::Lab;
use crate::{Result, auth};
use diesel_async::AsyncConnection;
use sillok_core::policy::Scope;
use sillok_link::tls::Mode;
use sillok_relay::{
    database::{connect::acquire, scope::principal},
    service::context::Wake,
};
use sillok_wire::{
    device::Device,
    membership::{Roster, Signed},
};
use std::time::Duration;
use uuid::Uuid;

/// Reuse the open HTTP connection and observe admission before stopping the listener.
#[tokio::test]
#[ignore = "requires unprivileged local PostgreSQL binaries"]
async fn shutdown_preserves_final_receipt() -> Result<()> {
    let lab = match Lab::start(None, false, Mode::Strict).await {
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
    let account = Uuid::now_v7();
    let relay = lab.relay.clone();
    let (session, _) = match auth::login(&relay, &lab.pem, "shutdown", account, &device, code).await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let user = relay.user(&session);
    let scope = Scope {
        archive: Uuid::now_v7(),
        stream: Uuid::now_v7(),
        epoch: 1,
    };
    let roster = match Signed::create(Roster::root(scope, account, &device), &device) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match user.publish(&roster).await {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let heads = match user.heads().await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let [head] = heads.as_slice() else {
        return Err(anyhow::anyhow!("expected one stream"));
    };

    let Some(service) = lab.service.upgrade() else {
        return Err(anyhow::anyhow!("missing relay"));
    };
    let mut stopping = service.hints.subscribe();
    let pool = lab.pool.clone();
    let mut conn = match acquire(&pool).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let actor = match principal(
        &mut conn,
        *blake3::hash(session.access.as_bytes()).as_bytes(),
    )
    .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut receipt = std::pin::pin!(user.acknowledge(scope.stream, head.cursor));
    let mut closing = std::pin::pin!(lab.shutdown());
    let held: Result<()> = conn.transaction(async |tx| {
        match actor.lock(tx, scope.stream).await {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let free = service.reads.available_permits();
        let admitted = async {
            while service.reads.available_permits() == free {
                tokio::task::yield_now().await;
            }
        };
        tokio::select! {
            _ = &mut receipt => return Err(anyhow::anyhow!("acknowledged a locked head")),
            result = tokio::time::timeout(Duration::from_secs(2), admitted) => {
                if result.is_err() {
                    return Err(anyhow::anyhow!("acknowledgement never reached the server"));
                }
            }
        }
        tokio::select! {
            _ = &mut closing => return Err(anyhow::anyhow!("database stopped with a pending acknowledgement")),
            wake = stopping.recv() => {
                if !matches!(wake, Ok(Wake::All)) {
                    return Err(anyhow::anyhow!("expected listener shutdown"));
                }
            }
        }
        Ok(())
    }).await;
    match held {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    drop(conn);
    drop(pool);
    drop(service);
    let (response, stopped) = tokio::join!(receipt, closing);
    match stopped {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let state = match response {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(state.position, head.cursor.position);
    assert_eq!((state.devices, state.applied), (1, 1));
    Ok(())
}
