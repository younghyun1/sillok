//! Offline inspection never writes to PostgreSQL. Recovery is explicit, isolated and fenced separately.
use crate::{
    config, envelope,
    error::{Error, Result},
    files,
    inventory::{Block, Inventory},
    objects,
    options::{Revision, destination},
};
use sillok_git::process::Repo;
use sillok_wire::{backup::Verifier, mirror::valid_id};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::{fs::File, io::AsyncWriteExt};

pub struct Export {
    pub identity: PathBuf,
    pub escrow_identity: PathBuf,
    pub output: PathBuf,
}

/// Make the output exclusive. Leave a hidden staging folder until all decryption checks pass.
fn stage(export: Export) -> Result<(Export, tempfile::TempDir)> {
    for path in [&export.identity, &export.escrow_identity] {
        match files::check(path, false) {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
    }
    match files::directory(&export.output, false) {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    match tempfile::Builder::new()
        .prefix(".incomplete-")
        .tempdir_in(&export.output)
    {
        Ok(value) => Ok((export, value)),
        Err(error) => Err(error.into()),
    }
}

async fn write(repo: &Repo, file: &mut File, key: &Path, part: &Block) -> Result<()> {
    let sealed = match objects::ciphertext(repo, part).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let plain = match envelope::decrypt(key, &sealed).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match file.write_all(&plain).await {
        Ok(()) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

async fn open(path: PathBuf) -> Result<File> {
    match files::blocking(move || files::create(&path)).await {
        Ok(value) => Ok(File::from_std(value)),
        Err(error) => Err(error),
    }
}

async fn flush(mut file: File) -> Result<()> {
    if let Err(error) = file.flush().await {
        return Err(error.into());
    }
    match file.sync_all().await {
        Ok(()) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// Reassemble pg_dump byte for byte and confirm it can be opened by the local PostgreSQL tools.
async fn export(repo: &Repo, inventory: &Inventory, output: Export) -> Result<()> {
    let (keys, staging) = match files::blocking(move || stage(output)).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let file = staging.path().join("database.dump");
    let mut db = match open(file.to_owned()).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    for part in std::iter::once(&inventory.header).chain(&inventory.body) {
        match write(repo, &mut db, &keys.identity, part).await {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
    }
    match flush(db).await {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    match envelope::tool("pg_restore")
        .arg("--list")
        .arg(&file)
        .stdout(Stdio::null())
        .status()
        .await
    {
        Ok(value) if value.success() => {}
        _ => return Err(Error::Catalog),
    }
    for (name, part) in [
        ("account.key", Some(&inventory.account)),
        ("push.key", inventory.push.as_ref()),
    ] {
        let Some(part) = part else { continue };
        let path = staging.path().join(name);
        let mut file = match open(path.to_owned()).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match write(repo, &mut file, &keys.escrow_identity, part).await {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        match flush(file).await {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        match files::blocking(move || config::secret(&path)).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    files::blocking(move || {
        match files::sync(staging.path()) {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        match std::fs::rename(staging.path(), keys.output.join("verified")) {
            Ok(()) => files::sync(&keys.output),
            Err(error) => Err(error.into()),
        }
    })
    .await
}

/// A revision and its verifying key come from outside the repository. No branch is implicitly trusted.
pub async fn recover(revision: Revision, output: Option<Export>) -> Result<()> {
    if !valid_id(&revision.anchor.commit) {
        return Err(Error::Integrity);
    }
    let remote = match destination(&revision.remote) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let (revision, pin, work) = match files::blocking(move || {
        match revision.ssh.validate() {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        let pin: Verifier = match files::json(&revision.anchor.verifier, false) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match tempfile::tempdir() {
            Ok(value) => Ok((revision, pin, value)),
            Err(error) => Err(error.into()),
        }
    })
    .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let repo = match revision
        .ssh
        .repository(work.path().join("snapshot.git"))
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let hash = &revision.anchor.commit;
    match objects::init(&repo, Some(hash)).await {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    let fetched = match revision.history_depth {
        Some(depth) => objects::history(&repo, &remote, hash, depth).await,
        None => objects::fetch(&repo, &remote, hash).await,
    };
    match fetched {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    let inventory = match objects::read(&repo, hash, &pin).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match output {
        Some(config) => match export(&repo, &inventory, config).await {
            Ok(()) => {}
            Err(error) => return Err(error),
        },
        None => match objects::verify_blocks(&repo, &inventory).await {
            Ok(()) => {}
            Err(error) => return Err(error),
        },
    }
    tracing::info!(snapshot_id=%hash,snapshot_time=%inventory.created,snapshot_blocks=inventory.body.len(),"Verified relay snapshot");
    files::blocking(move || match work.close() {
        Ok(()) => Ok(()),
        Err(error) => Err(error.into()),
    })
    .await
}
