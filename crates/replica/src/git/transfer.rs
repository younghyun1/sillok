//! Serialize private Git sync per profile, independently from the live HTTP worker.

use crate::{
    error::{Error, Result},
    store::{self, Store},
};
use jiff::Timestamp;
use sillok::vault::replica::{mirror::Mirror, outbox::Route};
use sillok_git::process::{self, Repo};
use uuid::Uuid;

pub(crate) async fn run(store: &Store, id: Uuid) -> Result<()> {
    let mut mirror = match store.call(move |vault| vault.mirror(id)).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match process::validate(&mirror.remote) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let mut repo = match Repo::create(&mirror.cache).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match std::env::var("SILLOK_GIT_BRANCH") {
        Ok(branch) => {
            if let Err(error) = repo.select_branch(&branch) {
                return Err(error.into());
            }
        }
        Err(std::env::VarError::NotPresent) => {}
        Err(_) => return Err(sillok_git::error::Error::Git("git_branch").into()),
    }
    let mut device = match store.call(|vault| vault.worker_device()).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut attempts = 0;
    loop {
        let tip = match repo
            .fetch(
                &mirror.remote,
                &mirror.branch,
                mirror.context.parent.as_deref(),
            )
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if let Some(tip) = tip {
            while mirror.context.parent.as_deref() != Some(&tip) {
                let entries = match repo.missing(mirror.context.parent.as_deref(), &tip).await {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                for commit in entries {
                    let raw = match repo.page(&commit).await {
                        Ok(value) => value,
                        Err(error) => return Err(error.into()),
                    };
                    let updated = match apply(store, mirror, commit, raw).await {
                        Ok(value) => value,
                        Err(error) => return Err(error),
                    };
                    mirror = updated;
                }
            }
        }
        loop {
            let outgoing = match store
                .call(move |vault| vault.outgoing(id, Route::Git))
                .await
            {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let Some(outgoing) = outgoing else {
                match store
                    .call(move |v| v.mirror_seen(id, Timestamp::now()))
                    .await
                {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                return Ok(());
            };
            let batch = store::crypto(move || {
                let batch = match outgoing.seal(&device) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok((batch, device))
            })
            .await;
            let (batch, returned) = match batch {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            device = returned;
            let (upload, _) = match store
                .call(move |vault| vault.stage(batch, Route::Git))
                .await
            {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let sealed = store::crypto(move || {
                let raw = match mirror.context.seal(&device, upload) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                Ok((mirror, device, raw))
            })
            .await;
            let (cache, signer, raw) = match sealed {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            mirror = cache;
            device = signer;
            let pushed = match repo
                .append(
                    mirror.context.parent.as_deref(),
                    &raw,
                    &mirror.branch,
                    &mirror.remote,
                )
                .await
            {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            match pushed {
                Some(commit) => {
                    let updated = match apply(store, mirror, commit, raw).await {
                        Ok(value) => value,
                        Err(error) => return Err(error),
                    };
                    mirror = updated;
                    attempts = 0;
                }
                None if attempts < 3 => {
                    attempts += 1;
                    break;
                }
                None => return Err(Error::Git("git_contended")),
            }
        }
    }
}

/// The writer pins a commit only after verifying its decrypted manifest and each signed event.
async fn apply(store: &Store, mirror: Mirror, commit: String, raw: Vec<u8>) -> Result<Mirror> {
    let verified = store::crypto(move || {
        let page = match mirror.verify(commit, &raw) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok((mirror, page))
    })
    .await;
    let (mut mirror, page) = match verified {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    store
        .call(move |vault| {
            match vault.mirror_page(&mut mirror, page, Timestamp::now()) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            Ok(mirror)
        })
        .await
}
