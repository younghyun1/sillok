//! The publisher is independent of the active relay, its request pool and any client fallback state.
use crate::{
    capture::capture,
    config::Publisher,
    error::{Error, Result},
    files, objects,
    options::Anchor,
    receipt::{self, Lease},
};
use std::path::PathBuf;

/// Hold the lease through the remote read-back and local durable receipt.
pub async fn run(
    config: PathBuf,
    state: PathBuf,
    anchor: Option<Anchor>,
    branch: Option<String>,
) -> Result<()> {
    let publisher = match files::blocking(move || Publisher::load(&config)).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let lease = match files::blocking(move || Lease::open(state)).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let settings = &publisher.config;
    let remote = &settings.remote;
    let mut repo = match settings.ssh.repository(lease.dir.join("cache.git")).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if let Some(name) = branch.as_ref().or(settings.branch.as_ref())
        && let Err(error) = repo.select_branch(name)
    {
        return Err(error.into());
    }
    let tip = match objects::tip(&repo, remote).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let old = match anchor {
        // Reseal every block with fresh keys. Never inherit deduplication tags from another signer.
        Some(anchor) => match lease.resume(&repo, remote, tip.as_deref(), anchor).await {
            Ok(()) => None,
            Err(error) => return Err(error),
        },
        None => match lease
            .previous(&repo, remote, &publisher.pin, tip.as_deref())
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        },
    };
    // Clean interrupted dumps too. Nothing from a failed run becomes a parent.
    match receipt::trim(&repo, tip.as_deref()).await {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    let next = match capture(&repo, &publisher, tip.as_deref(), old).await {
        Ok(Some(value)) => value,
        Ok(None) => {
            let Some(id) = tip else {
                return Err(Error::Integrity);
            };
            match lease.save(None, Some(id.to_owned())).await {
                Ok(()) => {
                    tracing::info!(snapshot_id=%id, snapshot_changed=false, "Relay snapshot current")
                }
                Err(error) => return Err(error),
            }
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    let (snapshot, data) = match next.sign(&publisher.signer, &publisher.pin) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let head = match objects::commit(&repo, &snapshot, &data).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    drop(snapshot);
    drop(data);
    match lease.save(Some(head.to_owned()), tip.to_owned()).await {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    match objects::publish(&repo, remote, &head, tip.as_deref()).await {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    match lease.save(None, Some(head.to_owned())).await {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    match receipt::trim(&repo, Some(&head)).await {
        Ok(()) => {
            tracing::info!(snapshot_id=%head,snapshot_changed=true,"Published encrypted relay snapshot")
        }
        Err(error) => return Err(error),
    }
    Ok(())
}
