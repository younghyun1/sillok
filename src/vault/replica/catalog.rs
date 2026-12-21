//! Small local-only settings and delivery summaries. No socket opens to render a status badge.

use crate::{
    error::SillokError as Error,
    local::network::{Connections, Offer, Peer},
    vault::{archive, profile::Vault},
};
use rusqlite::{Connection, OptionalExtension};
use sillok_wire::{device::Identity, directory::Address};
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
        let archives = match super::destinations::list(&self.conn) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let invitations = match offers(&self.conn) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        // No slot suggestion is needed until a locally verified invitation is available.
        let mut empty = Vec::with_capacity(2);
        if !invitations.is_empty() {
            for archive in [self.personal, self.work] {
                match self.empty_slot(archive) {
                    Ok(true) => empty.push(archive),
                    Ok(false) => {}
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(Connections {
            empty,
            origin,
            online,
            signed_in,
            strict,
            quic,
            active_quic,
            local_relay: false,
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
                issued: None,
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
                issued: (doc.roster.owner == device).then_some(scope.epoch),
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
