//! Prove that an unrelated archive can commit while the first HTTP/2 stream is blocked.
use crate::{Result, installation::Installation, server::Lab};
use diesel_async::AsyncConnection;
use jiff::Timestamp;
use sillok::{
    error::SillokError,
    local::network::{Control, Response},
    vault::profile::Vault,
};
use sillok_core::{
    client::Mutation,
    task::{Change, Item},
};
use sillok_link::tls::Mode;
use sillok_relay::database::{connect::acquire, scope::principal};
use std::time::Duration;
use uuid::Uuid;

/// More streams than fit in two scheduling windows.
const ARCHIVES: usize = 9;

/// Stage independent edits before starting a single bounded mobile catch-up.
fn edit_all(vault: &mut Vault) -> Result<(), SillokError> {
    let bindings = match vault.connections() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if bindings.archives.len() != ARCHIVES {
        return Err(sillok_core::Error::Reference.into());
    }
    for binding in bindings.archives {
        let change = Mutation {
            id: Uuid::now_v7(),
            change: Change::Save {
                base: None,
                item: Box::new(Item {
                    id: Uuid::now_v7(),
                    title: "Independent edit".into(),
                    ..Item::default()
                }),
            },
        };
        match vault.commit(binding.scope.archive, vec![change], Timestamp::now()) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let pending = match vault.connections() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(pending.archives.len(), ARCHIVES);
    assert!(pending.archives.iter().all(|d| d.queued == 1));
    Ok(())
}

/// The production acknowledgement takes the same row lock. Wait on vault
/// generation changes, never a delay, to observe the other durable receipts.
async fn hold_first(lab: &Lab, device: &Installation, first: Uuid) -> Result<()> {
    let mut conn = match acquire(&lab.pool).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let access = *blake3::hash(device.access.access.as_bytes()).as_bytes();
    let actor = match principal(&mut conn, access).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut catch_up = std::pin::pin!(device.control(Control::CatchUp));
    let held: Result<()> = conn.transaction(async |tx| {
        match actor.lock(tx, first).await {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let progress = device.until("independent uploads", move |vault| {
            let state = match vault.connections() {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            Ok(state.archives.len() == ARCHIVES
                && state.archives.iter().all(|d| {
                    d.error.is_none() && d.queued == i64::from(d.scope.stream == first)
                }))
        });
        tokio::select! {
            result = &mut catch_up => match result {
                Err(error) => Err(error),
                Ok(_) => Err(anyhow::anyhow!("catch-up completed with the first stream locked")),
            },
            result = tokio::time::timeout(Duration::from_secs(5), progress) => match result {
                Ok(done) => done,
                Err(_) => Err(anyhow::anyhow!("one blocked stream stalled independent uploads")),
            },
        }
    }).await;
    drop(conn);
    match held {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    match catch_up.await {
        Ok(Response::Done) => Ok(()),
        Ok(_) => Err(anyhow::anyhow!("unexpected catch-up response")),
        Err(error) => Err(error),
    }
}

/// Inspect both sides after releasing the lock. A retry cannot duplicate
/// the already accepted uploads or skip the last page acknowledgement.
async fn verify(lab: &Lab, device: &Installation) -> Result<()> {
    for n in 0..ARCHIVES {
        let archive = match device
            .client
            .store
            .call(move |vault| vault.add_archive(&format!("Concurrent {n}"), true))
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match device.control(Control::Publish { archive }).await {
            Ok(Response::Published { .. }) => {}
            Ok(_) => return Err(anyhow::anyhow!("missing publication")),
            Err(error) => return Err(error),
        }
    }
    match device.control(Control::Standby { paused: true }).await {
        Ok(Response::Done) => {}
        Ok(_) => return Err(anyhow::anyhow!("could not enter standby")),
        Err(error) => return Err(error),
    }
    match device.client.store.call(edit_all).await {
        Ok(()) => {}
        Err(error) => return Err(error.into()),
    }
    let owner = lab.relay.user(&device.access);
    let heads = match owner.heads().await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Some(head) = heads.first() else {
        return Err(anyhow::anyhow!("empty directory"));
    };
    assert_eq!(heads.len(), ARCHIVES);
    assert!(heads.iter().all(|h| h.cursor.position == 0));
    match hold_first(lab, device, head.scope.stream).await {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    let heads = match owner.heads().await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let local = match device.client.store.call(|vault| vault.connections()).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(heads.len(), ARCHIVES);
    assert_eq!(local.archives.len(), ARCHIVES);
    for head in heads {
        assert_eq!((head.cursor.position, head.acknowledged), (1, 1));
        assert!(local.archives.iter().any(|d| {
            d.scope == head.scope
                && d.service == Some(head.cursor)
                && d.queued == 0
                && d.acknowledged == 1
                && d.isolated == 0
                && d.error.is_none()
        }));
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "requires unprivileged local PostgreSQL binaries"]
async fn independent_archives_finish_while_the_first_is_locked() -> Result<()> {
    let lab = match Lab::start(None, false, Mode::Strict, false).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let code = match lab.bootstrap().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let device = match Installation::new(&lab, "overlap", code, false).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let result = verify(&lab, &device).await;
    let closed = device.host.close().await;
    let stopped = lab.shutdown().await;
    match (result, closed, stopped) {
        (Ok(()), Ok(()), Ok(())) => Ok(()),
        (Err(error), _, _) | (_, _, Err(error)) => Err(error),
        (_, Err(error), _) => Err(error.into()),
    }
}
