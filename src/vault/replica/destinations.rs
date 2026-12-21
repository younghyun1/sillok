//! Local, bounded delivery receipts and progress for all connected archives.
use crate::{error::SillokError as Error, local::network::Destination};
use data_encoding::BASE64URL_NOPAD;
use rusqlite::{Connection, Row};
use sillok_core::{Error as Domain, policy::Scope};
use sillok_wire::protocol::Cursor;
use uuid::Uuid;

/// The count subqueries are indexed ranges within one snapshot. Ledger bytes stay on disk.
pub(super) fn list(conn: &Connection) -> Result<Vec<Destination>, Error> {
    let mut stmt=match conn.prepare_cached("SELECT archive_id,archive_stream_id,archive_epoch,archive_checkpoint,
        s.destination_generation,s.destination_position,
        coalesce(s.destination_pending,0),
        (SELECT count(*) FROM isolated WHERE isolated_archive_id=archive_id),
        coalesce(exchange_acknowledged,0),coalesce(exchange_peers,0),coalesce(exchange_applied,0),
        s.destination_last_ms,s.destination_failure,g.destination_uri,g.destination_last_ms,
        coalesce(g.destination_pending,0),g.destination_failure
        FROM archive LEFT JOIN destination s ON s.destination_archive_id=archive_id AND s.destination_kind='service'
        LEFT JOIN destination g ON g.destination_archive_id=archive_id AND g.destination_kind='git'
        LEFT JOIN exchange ON exchange_archive_id=archive_id WHERE s.destination_archive_id IS NOT NULL OR g.destination_archive_id IS NOT NULL
        ORDER BY archive_name,archive_id LIMIT 257") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match stmt.query([]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut out = Vec::new();
    loop {
        let row = match rows.next() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let Some(row) = row else {
            break;
        };
        if out.len() == 256 {
            return Err(Domain::Limit.into());
        }
        let destination = match read(row) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        out.push(destination);
    }
    Ok(out)
}

fn read(row: &Row<'_>) -> Result<Destination, Error> {
    let archive = match row.get(0) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let stream = match row.get(1) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let epoch = match row.get(2) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let digest: [u8; 32] = match row.get(3) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let generation: Option<Uuid> = match row.get(4) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let service = match generation {
        Some(generation) => {
            let position = match row.get(5) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            Some(Cursor {
                generation,
                position,
            })
        }
        None => None,
    };
    let queued = match row.get(6) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let isolated = match row.get(7) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let acknowledged = match row.get(8) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let devices = match row.get(9) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let applied = match row.get(10) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let last_ms = match row.get(11) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let error = match row.get(12) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let git = match row.get(13) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let git_last_ms = match row.get(14) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let git_pending = match row.get(15) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let git_error = match row.get(16) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(Destination {
        scope: Scope {
            archive,
            stream,
            epoch,
        },
        pin: BASE64URL_NOPAD.encode(&digest),
        service,
        queued,
        isolated,
        acknowledged,
        devices,
        applied,
        last_ms,
        error,
        git,
        git_last_ms,
        git_pending,
        git_error,
    })
}
