//! Authenticate an entire contiguous delivery against durable epoch credentials off the writer.

use super::keys::{self, Pinned};
use crate::{
    error::SillokError as Error,
    vault::{column, profile::Vault},
};
use rusqlite::{Row, params_from_iter, types::ValueRef};
use sillok_core::{Error as Domain, policy::Role, task::Event};
use sillok_wire::{
    PAGE_COUNT,
    box_key::Key,
    device::Identity,
    download::Download,
    protocol::Cursor,
    transfer::{Delivery, Range},
};
use std::{collections::BTreeMap, fmt::Write as _};
use uuid::Uuid;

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
    authors: Vec<usize>,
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
        // A busy device may have produced every checkpoint in this page.
        // Load its credential once per epoch, but verify every signature.
        let mut distinct = BTreeMap::new();
        let mut authors = Vec::with_capacity(page.proofs.len());
        let mut args = Vec::with_capacity(2 * page.proofs.len() + 1);
        let mut sql = String::with_capacity(768 + 10 * page.proofs.len());
        sql.push_str("WITH wanted(n,e,d) AS (VALUES ");
        for proof in &page.proofs {
            let scope = proof.scope;
            if scope.archive != pin.scope.archive
                || scope.stream != pin.scope.stream
                || scope.epoch > pin.scope.epoch
            {
                return Err(Domain::Denied.into());
            }
            let identity = (scope.epoch, proof.signer);
            if let Some(&index) = distinct.get(&identity) {
                authors.push(index);
                continue;
            }
            let i = distinct.len();
            distinct.insert(identity, i);
            authors.push(i);
            if i != 0 {
                sql.push(',');
            }
            if write!(sql, "({i},?,?)").is_err() {
                return Err(Domain::Limit.into());
            }
            args.push(ValueRef::Integer(scope.epoch));
            args.push(ValueRef::Blob(proof.signer.as_bytes()));
        }
        args.push(ValueRef::Blob(pin.scope.archive.as_bytes()));
        sql.push_str(") SELECT n,archive_key_secret,signer_public,signer_account_id,member_role,m.membership_position,b.membership_position
            FROM wanted JOIN signer ON signer_epoch=e AND signer_device_id=d AND signer_archive_id=?
            JOIN member ON member_archive_id=signer_archive_id AND member_epoch=e AND member_account_id=signer_account_id
            JOIN archive_key ON archive_key_archive_id=signer_archive_id AND archive_key_epoch=e
            JOIN membership m ON m.membership_archive_id=signer_archive_id AND m.membership_epoch=e
            LEFT JOIN membership b ON b.membership_archive_id=signer_archive_id AND b.membership_epoch=e+1 ORDER BY n");
        let mut stmt = match self.conn.prepare_cached(&sql) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut rows = match stmt.query(params_from_iter(args)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut signers = Vec::with_capacity(distinct.len());
        loop {
            let row = match rows.next() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let Some(row) = row else {
                break;
            };
            match Signer::from_row(row, signers.len()) {
                Ok(signer) => signers.push(signer),
                Err(error) => return Err(error),
            }
        }
        drop(rows);
        drop(stmt);
        if signers.len() != distinct.len() {
            return Err(Domain::Denied.into());
        }
        Ok(Incoming {
            pin,
            page,
            signers,
            authors,
            next,
        })
    }
}

impl Signer {
    /// Borrow the encoded public identity and the source key until the next row.
    fn from_row(row: &Row<'_>, expected: usize) -> Result<Self, Error> {
        let (actor, after, through) =
            match (row.get::<_, u16>(0), row.get(3), row.get(5), row.get(6)) {
                (Ok(n), Ok(actor), Ok(after), Ok(through)) if expected == usize::from(n) => {
                    (actor, after, through)
                }
                (Err(error), ..)
                | (_, Err(error), ..)
                | (_, _, Err(error), _)
                | (.., Err(error)) => return Err(error.into()),
                _ => return Err(Domain::Denied.into()),
            };
        let raw = match column::blob(row, 1) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let key = match Key::read(raw) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let bytes = match column::blob(row, 2) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let public = match serde_json::from_slice(bytes) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let role = match column::role(row, 4) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self {
            key,
            public,
            actor,
            role,
            after,
            through,
        })
    }
}

impl Incoming {
    /// Resolve the signer of this proof, independent of the position within its batch.
    fn signer(&self, proof: usize) -> Option<&Signer> {
        match self.authors.get(proof) {
            Some(&index) => self.signers.get(index),
            None => None,
        }
    }

    /// Validate both checkpoint algorithms exactly once per proof, then each individual envelope.
    pub fn verify(self) -> Result<Verified, Error> {
        let next = self.next;
        for (i, proof) in self.page.proofs.iter().enumerate() {
            let signer = match self.signer(i) {
                Some(value) => value,
                None => return Err(Domain::Denied.into()),
            };
            match proof.verify(&signer.public, proof.scope) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        let mut events = Vec::with_capacity(self.page.entries.len());
        for entry in &self.page.entries {
            let signer = match self.signer(usize::from(entry.proof)) {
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
