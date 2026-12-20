//! Profile credential access and exclusive ownership.
#[cfg(not(target_arch = "wasm32"))]
use super::files;
use crate::error::SillokError as Error;
#[cfg(not(target_arch = "wasm32"))]
use crate::storage::{lock::FileLock, path::with_suffix};
use rusqlite::{Connection, params};
use sillok_wire::device::Device;
#[cfg(not(target_arch = "wasm32"))]
use sillok_wire::local::Header;
#[cfg(not(target_arch = "wasm32"))]
use std::{path::Path, time::Duration};
use uuid::Uuid;

/// Only the helper or a standalone explicit session can own this profile.
#[cfg(not(target_arch = "wasm32"))]
pub fn ownership(path: &Path) -> Result<FileLock, Error> {
    FileLock::acquire(
        &with_suffix(path, ".owner.lock"),
        Duration::from_millis(250),
    )
}

/// Never attempt ordinary SQLite when a switch was interrupted.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_header(path: &Path) -> Result<Header, Error> {
    if with_suffix(path, ".upgrade").exists() {
        return Err(Error::operation(
            "upgrade_pending",
            "resume the pending vault upgrade",
        ));
    }
    files::header(&with_suffix(path, ".keys"))
}

/// Borrow secrets directly from a single live SQLite row.
pub(super) fn identity(conn: &Connection) -> Result<(Uuid, Device), Error> {
    let mut stmt=match conn.prepare("SELECT profile_account_id,profile_device_id,profile_signer,profile_checkpoint_signer,profile_receiver FROM profile") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match stmt.query(params![]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let next = match rows.next() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let row = match next {
        Some(row) => row,
        None => {
            return Err(Error::datashape(
                "missing_identity",
                "missing profile identity",
            ));
        }
    };
    let account = match row.get(0) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let id = match row.get(1) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let signing = match row.get_ref(2) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let checkpoint = match row.get_ref(3) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let recipient = match row.get_ref(4) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (signing, checkpoint, recipient) =
        match (signing.as_blob(), checkpoint.as_blob(), recipient.as_str()) {
            (Ok(a), Ok(b), Ok(c)) => (a, b, c),
            _ => {
                return Err(Error::datashape(
                    "invalid_identity",
                    "invalid device record",
                ));
            }
        };
    let receiver = match recipient.parse() {
        Ok(value) => value,
        Err(_) => {
            return Err(Error::datashape(
                "invalid_identity",
                "invalid device receiver",
            ));
        }
    };
    let device = match Device::restore(id, signing, checkpoint, receiver) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok((account, device))
}
