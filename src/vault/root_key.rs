//! Bind unpublished archives to the account and identity on this installation.
use crate::error::SillokError as Error;
use rusqlite::{Connection, params};
use sillok_core::policy::Scope;
use sillok_wire::device::{Device, Identity};
use uuid::Uuid;
/// Before first publication, the local checkpoint binds the owner identity directly.
pub(super) fn checkpoint(
    scope: Scope,
    account: Uuid,
    identity: &Identity,
) -> Result<blake3::Hash, Error> {
    let bytes = match serde_json::to_vec(&("sillok-v2-genesis", scope, account, identity)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(blake3::hash(&bytes))
}

/// Update the unpublished roots while an unused profile adopts its authenticated account.
pub(super) fn bind_unpublished(
    conn: &Connection,
    account: Uuid,
    device: &Device,
) -> Result<(), Error> {
    let mut stmt=match conn.prepare("SELECT archive_id,archive_stream_id FROM archive WHERE archive_epoch=1 ORDER BY archive_id LIMIT 257") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let rows = match stmt.query_map([], |r| <(Uuid, Uuid)>::try_from(r)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let ids = match rows.collect::<rusqlite::Result<Vec<_>>>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    drop(stmt);
    if ids.len() > 256 {
        return Err(sillok_core::Error::Limit.into());
    }
    let identity = device.identity();
    let mut update =
        match conn.prepare("UPDATE archive SET archive_checkpoint=?1 WHERE archive_id=?2") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
    for (archive, stream) in ids {
        let hash = match checkpoint(
            Scope {
                archive,
                stream,
                epoch: 1,
            },
            account,
            &identity,
        ) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match update.execute(params![hash.as_bytes(), archive]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}
