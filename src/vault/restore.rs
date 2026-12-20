//! Restore only into a new profile. An interrupted two-file publication
//! leaves a durable key header that normal unlock can finish installing.
use super::{
    archive,
    bundle::Stage,
    cipher, credentials, files,
    profile::Vault,
    replica::{status, withdraw},
    schema,
};
use crate::{
    error::SillokError as Error,
    storage::path::{remove_if_exists, with_suffix},
};
use serde::{Deserialize, Serialize};
use sillok_core::policy::Role;
use sillok_wire::{
    box_key::{Cost, Key},
    local::{Header, Kit},
};
use std::path::Path;
use uuid::Uuid;

/// A pending header is authoritative only after the image has been installed.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    source_digest: [u8; 32],
    header: Header,
}

/// Refuse to replace an old vault, a plaintext store or an existing sidecar.
fn empty(path: &Path) -> Result<(), Error> {
    for suffix in [
        "",
        "-wal",
        "-shm",
        "-journal",
        ".keys",
        ".trusted",
        ".key-change",
        ".upgrade",
    ] {
        match std::fs::symlink_metadata(with_suffix(path, suffix)) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
            Ok(_) => {
                return Err(Error::operation(
                    "restore_exists",
                    "Restore requires an unused profile path.",
                ));
            }
        }
    }
    Ok(())
}

/// Recognize the window between the SQLCipher rename and header publication.
pub(super) fn pending(path: &Path) -> Result<Header, Error> {
    let intent = match files::header::<Pending>(&with_suffix(path, ".restoring")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(intent.header)
}

/// Only an authenticated open under exclusive profile ownership can promote
/// a pending header. Never replace an unrelated key file.
pub(super) fn finish(path: &Path, header: &Header) -> Result<(), Error> {
    let journal = with_suffix(path, ".restoring");
    let exists = match journal.try_exists() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !exists {
        return Ok(());
    }
    let expected = match pending(path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if &expected != header {
        return Err(super::rekey::changed());
    }
    let target = with_suffix(path, ".keys");
    let published = match target.try_exists() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !published {
        match files::write(&target, header, false) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    } else {
        let prior = match files::header::<Header>(&target) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if prior != expected {
            return Err(super::rekey::changed());
        }
    }
    match remove_if_exists(&journal) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    files::sync_parent(path)
}

impl Vault {
    /// Recover a lost installation with a new local password and offline
    /// recovery kit. A backup preserves device identity, never use it to pair.
    pub fn restore_file(
        path: &Path,
        source: &Path,
        kit: &Kit,
        password: &str,
        replacement: &Kit,
        cost: Cost,
    ) -> Result<Uuid, Error> {
        let _lock = match credentials::ownership(path) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match empty(path) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let mut stage = match Stage::load(source, kit, tempfile::tempdir_in(files::parent(path))) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let journal = with_suffix(path, ".restoring");
        let retry = match journal.try_exists() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if retry {
            let prior = match files::header::<Pending>(&journal) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if prior.source_digest != stage.digest {
                return Err(Error::operation(
                    "restore_pending",
                    "Retry the interrupted restore with the same backup.",
                ));
            }
        }
        let key = match Key::random() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let header = match Header::create(stage.profile, password, replacement, &key, cost) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if header.recover(kit).is_ok() {
            return Err(Error::invalid("reuse_kit", "Generate a new recovery key."));
        }
        match stage.rekey(key) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let digest = stage.digest;
        let (image, _dir, header) = match stage.check(header) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let profile = header.profile;
        let pending = Pending {
            source_digest: digest,
            header,
        };
        match files::write(&journal, &pending, retry) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match files::publish(image, path, false) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match finish(path, &pending.header) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(profile)
    }
}

impl Stage {
    /// Never restore a live session or an OS handle allocated by a different
    /// installation. Recompute deadlines locally without issuing any notifications.
    fn rekey(&mut self, key: Key) -> Result<(), Error> {
        let mut conn = match cipher::connect(self.image.path(), &self.key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match super::accelerators::open(&mut conn, self.profile) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match cipher::verify(&conn) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match status::clear_credentials(&mut conn) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let (account, _) = match credentials::identity(&conn) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let tx = match conn.transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match tx.execute("DELETE FROM delivery", []) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match tx.execute("DELETE FROM retired_alert", []) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match tx.execute("DELETE FROM briefing", []) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match tx.execute("DELETE FROM deadline", []) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match tx.execute("DELETE FROM invitation", []) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let archives = match archive::list(&tx, account) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let now = jiff::Timestamp::now();
        for entry in archives {
            if entry.role != Role::Viewer {
                match withdraw::enable(&tx, entry.scope.archive, account, now) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
            }
        }
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let mode = match conn.query_row("PRAGMA journal_mode=DELETE", [], |row| {
            row.get::<_, String>(0)
        }) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if mode != "delete" {
            return Err(Error::Busy("restore staging file is busy".into()));
        }
        match cipher::set_key(&conn, &key, true) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        drop(conn);
        self.key = key;
        let checked = match cipher::connect(self.image.path(), &self.key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        schema::verify(&checked, self.profile)
    }
}
