//! Reuse ciphertext by keyed content tags without storing a plaintext dump or a public plaintext hash.
use crate::{
    config::{Publisher, secret},
    database::Dump,
    envelope,
    error::{Error, Result},
    files,
    inventory::{BRANCH, Block, Inventory, MAX_BLOCKS, MAX_TOTAL},
    objects,
};
use jiff::Timestamp;
use sillok_git::process::Repo;
use std::collections::HashMap;

struct Builder<'a> {
    repo: &'a Repo,
    publisher: &'a Publisher,
    total: u64,
    reused: usize,
    unchanged: bool,
}

impl Builder<'_> {
    /// The recipient is part of the tag. Rotating it necessarily re-encrypts every affected block.
    fn tag(&self, domain: &[u8], recipient: &str, data: &[u8]) -> String {
        let mut h = blake3::Hasher::new_keyed(self.publisher.index.expose());
        h.update(b"sillok-backup-index-v1\0")
            .update(domain)
            .update(&[0]);
        h.update(recipient.as_bytes()).update(&[0]).update(data);
        h.finalize().to_hex().to_string()
    }

    /// Store an independently encrypted block. Never pass plaintext to hash-object.
    async fn fresh(&mut self, tag: String, recipient: &str, data: &[u8]) -> Result<Block> {
        let value = match envelope::encrypt(recipient, data).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let object = match objects::blob(self.repo, &value).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        self.unchanged = false;
        Ok(Block {
            object,
            tag,
            digest: blake3::hash(&value).to_hex().to_string(),
            bytes: value.len() as u32,
        })
    }

    /// Move the previous object description on a hit. A changed ordinal still requires a new inventory.
    async fn data(
        &mut self,
        index: usize,
        data: &[u8],
        prior: &mut HashMap<String, (usize, Block)>,
    ) -> Result<Block> {
        let recipient = self.publisher.config.recipient.as_str();
        let tag = self.tag(b"data", recipient, data);
        if let Some((old, mut part)) = prior.remove(&tag) {
            self.unchanged &= old == index;
            self.reused += 1;
            part.tag = tag;
            return Ok(part);
        }
        self.fresh(tag, recipient, data).await
    }

    /// Escrow identity material separately, including on otherwise unchanged snapshots.
    async fn key(&mut self, domain: &[u8], raw: &[u8], previous: Option<Block>) -> Result<Block> {
        let recipient = self.publisher.config.escrow.as_str();
        let tag = self.tag(domain, recipient, raw);
        if let Some(part) = previous
            && part.tag == tag
        {
            self.reused += 1;
            return Ok(part);
        }
        self.fresh(tag, recipient, raw).await
    }
}

/// Skip a new commit when the only change is the timestamp in a validated pg_dump header.
pub async fn capture(
    repo: &Repo,
    publisher: &Publisher,
    parent: Option<&str>,
    previous: Option<Inventory>,
) -> Result<Option<Inventory>> {
    let created = Timestamp::now();
    let mut builder = Builder {
        repo,
        publisher,
        total: 0,
        reused: 0,
        unchanged: previous.is_some(),
    };
    let mut prior = HashMap::new();
    let (old_header, old_account, old_push) = match previous {
        Some(old) => {
            for (i, mut block) in old.body.into_iter().enumerate() {
                prior.insert(std::mem::take(&mut block.tag), (i, block));
            }
            (Some(old.header), Some(old.account), old.push)
        }
        None => (None, None, None),
    };
    let settings = &publisher.config;
    let source = &settings.source;
    let (mut dump, prefix) = match Dump::open(source).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut body = Vec::new();
    loop {
        let data = match dump.next().await {
            Ok(Some(bytes)) => bytes,
            Ok(None) => break,
            Err(error) => return Err(error),
        };
        if body.len() >= MAX_BLOCKS {
            return Err(Error::Limit);
        }
        let part = match builder.data(body.len(), data, &mut prior).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        builder.total += u64::from(part.bytes);
        if builder.total > MAX_TOTAL {
            return Err(Error::Limit);
        }
        body.push(part);
    }
    let path = source.account_key.to_owned();
    let raw = match files::blocking(move || secret(&path)).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match dump.finish(&raw).await {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    builder.unchanged &= prior.is_empty() && old_push.is_some() == source.push_key.is_some();
    drop(prior);
    let account = match builder.key(b"account", &raw, old_account).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    drop(raw);
    let push = match &source.push_key {
        Some(path) => {
            let path = path.to_owned();
            let raw = match files::blocking(move || secret(&path)).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            match builder.key(b"push", &raw, old_push).await {
                Ok(value) => Some(value),
                Err(error) => return Err(error),
            }
        }
        None => None,
    };
    let tag = builder.tag(b"header", &settings.recipient, &prefix[..12]);
    if builder.unchanged && old_header.is_some_and(|part| part.tag == tag) {
        return Ok(None);
    }
    let header = match builder.fresh(tag, &settings.recipient, &prefix).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    tracing::info!(
        snapshot_blocks = body.len(),
        snapshot_reused = builder.reused,
        snapshot_bytes = builder.total,
        "Prepared encrypted database snapshot"
    );
    Ok(Some(Inventory {
        version: 1,
        branch: BRANCH.to_owned(),
        parent: parent.map(str::to_owned),
        created,
        header,
        body,
        account,
        push,
    }))
}
