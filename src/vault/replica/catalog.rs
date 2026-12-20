//! Small local-only settings and delivery summaries. No socket opens to render a status badge.

use crate::{
    error::SillokError as Error,
    local::network::{Connections, Destination, Offer, Peer},
    vault::{archive, profile::Vault},
};
use data_encoding::BASE64URL_NOPAD;
use rusqlite::{Connection, OptionalExtension, Row};
use sillok_core::{Error as Domain, policy::Scope};
use sillok_wire::{device::Identity, directory::Address, protocol::Cursor};
use uuid::Uuid;

impl Vault {
    /// List pending work and service state from the same local transaction owner.
    pub fn connections(&self) -> Result<Connections, Error> {
        let row=match self.conn.query_row("SELECT connection_origin,connection_online,connection_strict,connection_quic,connection_active_quic,connection_error,
            EXISTS(SELECT 1 FROM credential WHERE credential_origin=connection_origin) FROM connection WHERE connection_id=1",
            [],|r|<(String,bool,bool,bool,bool,Option<String>,bool)>::try_from(r)).optional() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let (origin, online, strict, quic, active_quic, error, signed_in) = match row {
            Some((url, live, strict, quic, active_quic, error, auth)) => {
                (Some(url), live, strict, quic, active_quic, error, auth)
            }
            None => (None, false, true, false, false, None, false),
        };
        let fingerprint = match self.fingerprint() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let archives = match destinations(&self.conn) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let invitations = match offers(&self.conn) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Connections {
            origin,
            online,
            signed_in,
            strict,
            quic,
            active_quic,
            error,
            fingerprint,
            archives,
            invitations,
        })
    }

    /// Fingerprints and membership rights are visible only within an authorized local archive.
    pub fn peers(&self, id: Uuid) -> Result<Vec<Peer>, Error> {
        let (scope, _) = match archive::access(&self.conn, id, self.account) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let has: bool = match self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM membership WHERE membership_archive_id=?1)",
            [id],
            |r| r.get(0),
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if !has {
            let fingerprint = match self.fingerprint() {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            return Ok(vec![Peer {
                address: Address {
                    account: self.account,
                    device: self.device.id,
                },
                role: sillok_core::policy::Role::Owner,
                fingerprint,
                since: 1,
                after: 0,
            }]);
        }
        let doc = match self.roster(scope) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut out = Vec::with_capacity(doc.roster.members.len());
        for member in doc.roster.members {
            let Identity { device, .. } = member.identity;
            let fingerprint = match member.identity.fingerprint() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            out.push(Peer {
                address: Address {
                    account: member.account,
                    device,
                },
                role: member.role,
                fingerprint,
                since: member.since,
                after: member.after,
            });
        }
        Ok(out)
    }

    /// Return the oldest priority of pending work without materializing events.
    pub fn pending(&self) -> Result<Option<bool>, Error> {
        let value = match self
            .conn
            .query_row(
                "SELECT outbox_priority FROM outbox WHERE outbox_kind='service'
            ORDER BY outbox_priority DESC,outbox_sequence LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(value)
    }
}

fn offers(conn: &Connection) -> Result<Vec<Offer>, Error> {
    let mut stmt=match conn.prepare_cached("SELECT invitation_offer FROM invitation WHERE invitation_expires_ms>?1 ORDER BY invitation_expires_ms LIMIT 256") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match stmt.query([jiff::Timestamp::now().as_millisecond()]) {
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
        let raw: Vec<u8> = match row.get(0) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let offer = match serde_json::from_slice(&raw) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        out.push(offer);
    }
    Ok(out)
}

/// The count subqueries are indexed ranges within one snapshot. Ledger bytes stay on disk.
fn destinations(conn: &Connection) -> Result<Vec<Destination>, Error> {
    let mut stmt=match conn.prepare_cached("SELECT archive_id,archive_stream_id,archive_epoch,archive_checkpoint,
        s.destination_generation,s.destination_position,
        (SELECT count(*) FROM outbox WHERE outbox_archive_id=archive_id AND outbox_kind='service'),
        (SELECT count(*) FROM isolated WHERE isolated_archive_id=archive_id),
        coalesce(exchange_acknowledged,0),coalesce(exchange_peers,0),coalesce(exchange_applied,0),
        s.destination_last_ms,s.destination_failure,g.destination_uri,g.destination_last_ms,
        (SELECT count(*) FROM outbox WHERE outbox_archive_id=archive_id AND outbox_kind='git'),g.destination_failure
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
