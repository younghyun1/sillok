//! Recover a physical database backup plus a subsequent encrypted action into an isolated cluster.

use crate::{
    Result,
    installation::{Installation, PASSPHRASE},
    postgres::Cluster,
};
use jiff::Timestamp;
use sillok::vault::profile::Vault;
use sillok_relay::database::{
    connect::{Pool, acquire},
    fence::Offline,
    model::Principal,
    pages, scope, sessions, streams,
};
use std::{path::PathBuf, sync::Arc};
use uuid::Uuid;

/// Append a byte to a copy. Rejection at EOF must roll back the previously inserted object too.
fn corrupt(path: &std::path::Path) -> Result<PathBuf> {
    let invalid = path.with_extension("invalid");
    let mut bytes = match std::fs::read(path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    bytes.push(0);
    match std::fs::write(&invalid, bytes) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(invalid)
}

/// Stand in for reauthentication on the second cluster with no HTTP service.
async fn login(pool: &Pool, device: &Installation) -> Result<Principal> {
    let mut conn = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let access = *blake3::hash(device.access.access.as_bytes()).as_bytes();
    if scope::principal(&mut conn, access).await.is_ok() {
        return Err(anyhow::anyhow!("restored login remained valid"));
    }
    let address = device.address;
    let session = match sessions::create(
        &mut conn,
        address.account,
        address.device,
        Timestamp::now(),
    )
    .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let new = *blake3::hash(session.access.as_bytes()).as_bytes();
    let actor = match scope::principal(&mut conn, new).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(actor)
}

/// A restricted participant must be able to verify only their entitled suffix.
async fn resume(
    pool: &Pool,
    device: &Installation,
    stream: Uuid,
    path: PathBuf,
    after: i64,
) -> Result<()> {
    let actor = match login(pool, device).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let rows = match streams::list(pool, actor, Some(stream)).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let [head] = rows.as_slice() else {
        return Err(anyhow::anyhow!("missing restored stream"));
    };
    let head = *head;
    if head.after != after || head.acknowledged != after || head.cursor.position != 4 {
        return Err(anyhow::anyhow!(
            "incorrect recovered position or privacy boundary"
        ));
    }
    let copy = path.clone();
    match device.client.store.call(move |v| v.backup(&copy)).await {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let unlocked = match tokio::task::spawn_blocking(move || Vault::unlock(&path, PASSPHRASE)).await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut vault = match unlocked {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let pinned = match vault.pin(head.scope.archive) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Some(pin) = pinned else {
        return Err(anyhow::anyhow!("no cursor in vault backup"));
    };
    let mut invalid = match streams::proof(pool, actor, stream).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    invalid.record.end.digest[0] ^= 1;
    if vault.review(pin, head, invalid).is_ok() {
        return Err(anyhow::anyhow!("tampered proof accepted"));
    }
    let signed = match streams::proof(pool, actor, stream).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut review = match vault.review(pin, head, signed) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut cursor = after;
    while let Some(range) = review.range() {
        if range.after != cursor {
            return Err(anyhow::anyhow!("noncontiguous restoration"));
        }
        let page = match pages::page(pool, actor, stream, range).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        cursor += page.entries.len() as i64;
        let next = match vault.compare(review, page) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        review = next;
    }
    let current = match vault.resume_generation(review) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if current.cursor != head.cursor
        || current.cursor.generation == pin.cursor.generation
        || cursor != 4
    {
        return Err(anyhow::anyhow!("generation failed to advance"));
    }
    match vault.doctor() {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// The original service stays live. The restored cluster must refuse runtime startup until reconciliation.
pub async fn exercise(
    cluster: Cluster,
    stream: Uuid,
    owner: &Installation,
    peer: &Installation,
) -> Result<()> {
    let cluster = Arc::new(cluster);
    let result = restore(&cluster, stream, owner, peer).await;
    match tokio::task::spawn_blocking(move || drop(cluster)).await {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    result
}

/// The owner supplies the fourth sealed object, originally signed by the participant.
async fn restore(
    cluster: &Arc<Cluster>,
    stream: Uuid,
    owner: &Installation,
    peer: &Installation,
) -> Result<()> {
    let runtime = cluster.connect("sillok_runtime");
    for role in ["sillok_runtime", "sillok_migrator", "sillok_bootstrap"] {
        if Offline::open(&cluster.connect(role)).await.is_ok() {
            return Err(anyhow::anyhow!("unexpected privileged recovery for {role}"));
        }
    }
    if cluster.connect("sillok_recovery").pool().await.is_ok() {
        return Err(anyhow::anyhow!(
            "restore credential allowed service startup"
        ));
    }
    let admin = cluster.connect("sillok_recovery");
    let mut offline = match Offline::open(&admin).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let count = match offline.fence().await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if count != 1 || runtime.pool().await.is_ok() || offline.fence().await.is_ok() {
        return Err(anyhow::anyhow!("missing recovery fence"));
    }
    let issue = match offline.challenge(stream).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if issue.restored != 3 {
        return Err(anyhow::anyhow!("base backup at unexpected position"));
    }
    let file = cluster.path().join("sealed.repair");
    let path = file.clone();
    if peer
        .client
        .store
        .call(move |v| v.repair(issue, &path))
        .await
        .is_ok()
    {
        return Err(anyhow::anyhow!("participant authorized recovery"));
    }
    let path = file.clone();
    let end = match owner
        .client
        .store
        .call(move |v| v.repair(issue, &path))
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if end.position != 4 {
        return Err(anyhow::anyhow!("repair missing offline action"));
    }
    let path = file.clone();
    let copied = match tokio::task::spawn_blocking(move || corrupt(&path)).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let invalid = match copied {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if offline.apply(invalid).await.is_ok() {
        return Err(anyhow::anyhow!("oversized repair accepted"));
    }
    let again = match offline.challenge(stream).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if again != issue {
        return Err(anyhow::anyhow!("partial repair committed"));
    }
    let restored = match offline.apply(file.clone()).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if restored != 4 || offline.apply(file).await.is_ok() {
        return Err(anyhow::anyhow!("repair replay accepted"));
    }
    let pending = match offline.pending().await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !pending.is_empty() {
        return Err(anyhow::anyhow!("pending recovery after completion"));
    }
    drop(offline);
    match Arc::clone(cluster).retire_recovery().await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    if Offline::open(&admin).await.is_ok() {
        return Err(anyhow::anyhow!("restore credential survived teardown"));
    }
    let pool = match cluster.connect("sillok_runtime").pool().await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match resume(&pool, owner, stream, cluster.path().join("owner.db"), 0).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    resume(&pool, peer, stream, cluster.path().join("peer.db"), 3).await
}
