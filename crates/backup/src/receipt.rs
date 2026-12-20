//! Hold an exclusive lease across pg_dump and publication. A pending commit covers a lost push response.
use crate::{
    error::{Error, Result},
    files,
    inventory::Inventory,
    objects,
    options::Anchor,
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sillok_git::process::Repo;
use sillok_wire::{backup::Verifier, mirror::valid_id};
use std::{fs::File, path::PathBuf};

#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub acknowledged: Option<String>,
    pub pending: Option<String>,
    pub last_success: Option<Timestamp>,
}

pub struct Lease {
    _lock: File,
    pub receipt: Receipt,
    pub dir: PathBuf,
}

impl Receipt {
    /// Require fresh state, or a retry of a handover interrupted before the remote accepted it.
    /// A writer that already recorded success must never replace its trust pin this way.
    pub fn transition(&self, expected: &str, observed: Option<&str>) -> Result<()> {
        let eligible = match (&self.acknowledged, &self.pending) {
            (None, None) => true,
            (Some(parent), Some(_)) => parent == expected,
            _ => false,
        };
        if eligible
            && self.last_success.is_none()
            && valid_id(expected)
            && observed == Some(expected)
        {
            Ok(())
        } else {
            Err(Error::Diverged)
        }
    }

    /// Only the last known head or a locally staged push can be adopted without operator review.
    pub fn check(&self, observed: Option<&str>) -> Result<()> {
        if observed == self.acknowledged.as_deref()
            || (observed.is_some() && observed == self.pending.as_deref())
        {
            Ok(())
        } else {
            Err(Error::Diverged)
        }
    }
}

impl Lease {
    /// Never infer permission to recreate a deleted branch from a failed state-file read.
    pub fn open(dir: PathBuf) -> Result<Self> {
        match files::directory(&dir, true) {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        let lock = match File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("lock"))
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if lock.try_lock().is_err() {
            return Err(Error::Busy);
        }
        let record = dir.join("receipt");
        let receipt: Receipt = match record.try_exists() {
            Ok(true) => match files::json(&record, true) {
                Ok(value) => value,
                Err(error) => return Err(error),
            },
            Ok(false) if !dir.join("cache.git").exists() => {
                let new = Receipt::default();
                match files::replace(&record, &new) {
                    Ok(()) => new,
                    Err(error) => return Err(error),
                }
            }
            _ => return Err(Error::Integrity),
        };
        if receipt
            .pending
            .iter()
            .chain(&receipt.acknowledged)
            .any(|v| !valid_id(v))
        {
            return Err(Error::Integrity);
        }
        Ok(Self {
            _lock: lock,
            receipt,
            dir,
        })
    }

    /// Do not hold a mutable filesystem handle across an await.
    pub async fn save(&self, pending: Option<String>, acknowledged: Option<String>) -> Result<()> {
        let last_success = if pending.is_none() {
            Some(Timestamp::now())
        } else {
            self.receipt.last_success
        };
        let next = Receipt {
            acknowledged,
            pending,
            last_success,
        };
        let path = self.dir.join("receipt");
        files::blocking(move || files::replace(&path, &next)).await
    }

    /// Authenticate the current remote independently of both the local cache and the new signer.
    pub async fn resume(
        &self,
        repo: &Repo,
        remote: &str,
        tip: Option<&str>,
        anchor: Anchor,
    ) -> Result<()> {
        let Anchor { commit, verifier } = anchor;
        match self.receipt.transition(&commit, tip) {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        let pin: Verifier = match files::blocking(move || files::json(&verifier, false)).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match objects::init(repo, tip).await {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        match objects::fetch(repo, remote, &commit).await {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        let snapshot = match objects::read(repo, &commit, &pin).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        objects::verify_blocks(repo, &snapshot).await
    }

    /// Rehydrate a missing ciphertext cache by pinned ID, never by trusting an advertised remote branch.
    pub async fn previous(
        &self,
        repo: &Repo,
        remote: &str,
        pin: &Verifier,
        tip: Option<&str>,
    ) -> Result<Option<Inventory>> {
        match self.receipt.check(tip) {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        match objects::init(repo, tip).await {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        let Some(hash) = tip else { return Ok(None) };
        if repo.run(&["cat-file", "-e", hash], &[], 0).await.is_err() {
            match objects::fetch(repo, remote, hash).await {
                Ok(()) => {}
                Err(error) => return Err(error),
            }
        }
        let previous = match objects::read(repo, hash, pin).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if self.receipt.acknowledged.as_deref() != tip {
            if self.receipt.acknowledged != previous.parent {
                return Err(Error::Diverged);
            }
            match self.save(None, Some(hash.to_owned())).await {
                Ok(()) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(Some(previous))
    }
}

/// The remote retains linear history. This exclusive local cache retains only the last tree.
/// All normal writes are loose objects. A fetched pack can contain at most one pinned revision.
pub async fn trim(repo: &Repo, tip: Option<&str>) -> Result<()> {
    if let Some(hash) = tip {
        if !valid_id(hash) {
            return Err(Error::Integrity);
        }
        match repo
            .run(&["update-ref", "refs/sillok/latest", hash], &[], 0)
            .await
        {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let boundary = repo.dir.join("shallow");
        let line = format!("{hash}\n");
        match files::blocking(move || files::atomic(&boundary, line.as_bytes())).await {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
    }
    match repo
        .run(&["prune", "--expire=now", "--no-progress"], &[], 1024)
        .await
    {
        Ok(_) => Ok(()),
        Err(error) => Err(error.into()),
    }
}
