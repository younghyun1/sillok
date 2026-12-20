//! Authenticate an entire contiguous delivery against durable epoch credentials off the writer.

use super::keys::{self, Pinned};
use crate::{
    error::SillokError as Error,
    vault::{archive, profile::Vault},
};
use rusqlite::{params_from_iter, types::Value};
use sillok_core::{Error as Domain, policy::Role, task::Event};
use sillok_wire::{
    PAGE_COUNT,
    box_key::Key,
    device::Identity,
    download::Download,
    protocol::Cursor,
    transfer::{Delivery, Range},
};
use uuid::Uuid;
use zeroize::Zeroizing;

struct Signer {
    key: Key,
    public: Identity,
    actor: Uuid,
    role: Role,
    after: i64,
    through: Option<i64>,
}

/// Contains only the material necessary for the current page, never the profile credential.
pub struct Incoming {
    pin: Pinned,
    page: Delivery,
    signers: Vec<Signer>,
    next: Cursor,
}

/// The writer accepts only verified, non-forgeable projections.
pub struct Verified {
    pub(super) pin: Pinned,
    pub(super) page: Delivery,
    pub(super) next: Cursor,
    pub(super) events: Vec<(Event, Role)>,
}

impl Vault {
    /// Locally supplied pages require the same coverage checks as network downloads.
    pub fn incoming(&self, pin: Pinned, page: Delivery) -> Result<Incoming, Error> {
        let range = Range {
            generation: pin.cursor.generation,
            after: pin.cursor.position,
            through: None,
        };
        let download = match Download::local(page, range) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        self.incoming_page(pin, download)
    }

    /// One bounded indexed join avoids one lookup per event or historical epoch.
    pub fn incoming_page(&self, pin: Pinned, download: Download) -> Result<Incoming, Error> {
        let (page, next) = download.into_parts();
        let current = match keys::pinned(&self.conn, pin.scope.archive, self.account) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if current != Some(pin)
            || page.after != pin.cursor
            || page.proofs.len() > PAGE_COUNT
            || page.proofs.is_empty()
        {
            return Err(Domain::Denied.into());
        }
        let mut args = Vec::with_capacity(2 * page.proofs.len() + 1);
        let mut sql = String::from("WITH wanted(n,e,d) AS (VALUES ");
        for (i, proof) in page.proofs.iter().enumerate() {
            let scope = proof.scope;
            if scope.archive != pin.scope.archive
                || scope.stream != pin.scope.stream
                || scope.epoch > pin.scope.epoch
            {
                return Err(Domain::Denied.into());
            }
            if i != 0 {
                sql.push(',');
            }
            sql.push_str(&format!("({i},?,?)"));
            args.push(Value::Integer(scope.epoch));
            args.push(Value::Blob(proof.signer.as_bytes().to_vec()));
        }
        args.push(Value::Blob(pin.scope.archive.as_bytes().to_vec()));
        sql.push_str(") SELECT n,archive_key_secret,signer_public,signer_account_id,member_role,m.membership_position,b.membership_position
            FROM wanted JOIN signer ON signer_epoch=e AND signer_device_id=d AND signer_archive_id=?
            JOIN member ON member_archive_id=signer_archive_id AND member_epoch=e AND member_account_id=signer_account_id
            JOIN archive_key ON archive_key_archive_id=signer_archive_id AND archive_key_epoch=e
            JOIN membership m ON m.membership_archive_id=signer_archive_id AND m.membership_epoch=e
            LEFT JOIN membership b ON b.membership_archive_id=signer_archive_id AND b.membership_epoch=e+1 ORDER BY n");
        let mut stmt = match self.conn.prepare(&sql) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut rows = match stmt.query(params_from_iter(args)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut signers = Vec::with_capacity(page.proofs.len());
        loop {
            let row = match rows.next() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let Some(row) = row else {
                break;
            };
            let (n, raw, bytes, actor, label, after, through) =
                match <(u32, Vec<u8>, Vec<u8>, Uuid, String, i64, Option<i64>)>::try_from(row) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
            let raw = Zeroizing::new(raw);
            if n as usize != signers.len() {
                return Err(Domain::Denied.into());
            }
            let public = match serde_json::from_slice(&bytes) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let key = match Key::read(&raw) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let role = match archive::parse_role(&label) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            signers.push(Signer {
                key,
                public,
                actor,
                role,
                after,
                through,
            });
        }
        if signers.len() != page.proofs.len() {
            return Err(Domain::Denied.into());
        }
        Ok(Incoming {
            pin,
            page,
            signers,
            next,
        })
    }
}

impl Incoming {
    /// Validate both checkpoint algorithms exactly once per proof, then each individual envelope.
    pub fn verify(self) -> Result<Verified, Error> {
        let next = self.next;
        for (proof, signer) in self.page.proofs.iter().zip(&self.signers) {
            match proof.verify(&signer.public, proof.scope) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        let mut events = Vec::with_capacity(self.page.entries.len());
        for entry in &self.page.entries {
            let signer = match self.signers.get(usize::from(entry.proof)) {
                Some(value) => value,
                None => return Err(Domain::Denied.into()),
            };
            if entry.position <= signer.after
                || signer.through.is_some_and(|end| entry.position > end)
            {
                return Err(Domain::Denied.into());
            }
            let event = match entry.object.open(
                &signer.public,
                signer.actor,
                entry.object.header.scope,
                signer.role,
                &signer.key,
            ) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            events.push((event, signer.role));
        }
        Ok(Verified {
            pin: self.pin,
            page: self.page,
            next,
            events,
        })
    }
}
