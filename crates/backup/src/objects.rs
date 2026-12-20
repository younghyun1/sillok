//! Only validated object IDs enter Git plumbing. Never check out or execute repository content.
use crate::{
    error::{Error, Result},
    inventory::{Block, Inventory, MAX_BLOCKS, MAX_MANIFEST, REFERENCE},
};
use sillok_git::process::Repo;
use sillok_wire::{backup::Verifier, mirror::valid_id};

/// Require exactly the requested branch and refuse malformed or ambiguous listings.
pub async fn tip(repo: &Repo, remote: &str) -> Result<Option<String>> {
    let line = match repo
        .text(&["ls-remote", "--refs", "--", remote, REFERENCE], &[])
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if line.is_empty() {
        return Ok(None);
    }
    match line.split_once('\t') {
        Some((id, name)) if name == REFERENCE && valid_id(id) => Ok(Some(id.to_owned())),
        _ => Err(Error::Integrity),
    }
}

/// All commits are made in a private bare repository with no inherited configuration or hooks.
pub async fn init(repo: &Repo, head: Option<&str>) -> Result<()> {
    let format = if head.is_some_and(|v| v.len() == 64) {
        "--object-format=sha256"
    } else {
        "--object-format=sha1"
    };
    match repo
        .run(
            &["init", "--bare", "--quiet", "--template=", format],
            &[],
            512,
        )
        .await
    {
        Ok(_) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// Restore fetches precisely the requested commit, omitting all other branches and older snapshots.
pub async fn fetch(repo: &Repo, remote: &str, hash: &str) -> Result<()> {
    if !valid_id(hash) {
        return Err(Error::Integrity);
    }
    match repo
        .run(
            &[
                "fetch",
                "--depth=1",
                "--no-tags",
                "--quiet",
                "--no-write-fetch-head",
                "--no-recurse-submodules",
                "--",
                remote,
                hash,
            ],
            &[],
            1024,
        )
        .await
    {
        Ok(_) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

async fn id(repo: &Repo, args: &[&str], bytes: &[u8]) -> Result<String> {
    match repo.text(args, bytes).await {
        Ok(value) if valid_id(&value) => Ok(value),
        Ok(_) => Err(Error::Integrity),
        Err(error) => Err(error.into()),
    }
}

/// The only blobs written here are sealed data or the signed inventory.
pub async fn blob(repo: &Repo, data: &[u8]) -> Result<String> {
    id(repo, &["hash-object", "-w", "--stdin"], data).await
}

/// Commit only the validated inventory. Its authenticated parent is also the sole Git parent.
pub async fn commit(repo: &Repo, snapshot: &Inventory, data: &[u8]) -> Result<String> {
    let manifest = match blob(repo, data).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let tree = match id(repo, &["mktree"], snapshot.listing(&manifest).as_bytes()).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut args = vec!["commit-tree", &tree];
    if let Some(parent) = &snapshot.parent {
        args.extend(["-p", parent]);
    }
    id(repo, &args, b"Sillok encrypted relay snapshot\n").await
}

/// Compare-and-swap even on branch creation or concurrent deletion. No unconstrained force push.
pub async fn publish(repo: &Repo, remote: &str, head: &str, parent: Option<&str>) -> Result<()> {
    let base = match parent {
        Some(value) => value,
        None => "",
    };
    let lease = format!("--force-with-lease={REFERENCE}:{base}");
    let target = format!("{head}:{REFERENCE}");
    match repo
        .run(
            &[
                "push",
                "--quiet",
                "--no-verify",
                &lease,
                "--",
                remote,
                &target,
            ],
            &[],
            1024,
        )
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match tip(repo, remote).await {
        Ok(Some(value)) if value == head => Ok(()),
        Ok(_) => Err(Error::Diverged),
        Err(error) => Err(error),
    }
}

/// Cat-file reads raw commit bytes even at a shallow boundary, unlike rev-list.
async fn check_parent(repo: &Repo, revision: &str, expected: Option<&str>) -> Result<()> {
    let raw = match repo.text(&["cat-file", "commit", revision], &[]).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut parents = raw
        .lines()
        .take_while(|s| !s.is_empty())
        .filter_map(|s| s.strip_prefix("parent "));
    if parents.next() != expected || parents.next().is_some() {
        return Err(Error::Integrity);
    }
    Ok(())
}

/// Verify the trusted public pin before interpreting the inventory and require an exact tree match.
pub async fn read(repo: &Repo, revision: &str, pin: &Verifier) -> Result<Inventory> {
    if !valid_id(revision) {
        return Err(Error::Integrity);
    }
    let manifest = match id(
        repo,
        &["rev-parse", "--verify", &format!("{revision}:inventory")],
        &[],
    )
    .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let raw = match repo
        .run(&["cat-file", "blob", &manifest], &[], MAX_MANIFEST)
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let contents = match Inventory::read(&raw, pin) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match check_parent(repo, revision, contents.parent.as_deref()).await {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    match repo
        .run(&["ls-tree", revision], &[], (MAX_BLOCKS + 4) * 96)
        .await
    {
        Ok(list) if list == contents.listing(&manifest).as_bytes() => Ok(contents),
        _ => Err(Error::Integrity),
    }
}

/// A Git object identifier is never the sole authentication check for an encrypted block.
pub async fn ciphertext(repo: &Repo, block: &Block) -> Result<Vec<u8>> {
    match repo
        .run(
            &["cat-file", "blob", &block.object],
            &[],
            block.bytes as usize,
        )
        .await
    {
        Ok(value)
            if value.len() == block.bytes as usize
                && blake3::hash(&value).to_hex().as_str() == block.digest =>
        {
            Ok(value)
        }
        _ => Err(Error::Integrity),
    }
}
