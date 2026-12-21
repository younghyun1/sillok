//! Apply authorized changes, projection, immutable object, receipt and cursor as a unit.

use super::{
    assignment::{self, Layout},
    keys::{self, Pinned},
    outbox::Route,
    receipt, seal,
    verify::Verified,
};
use crate::{
    error::SillokError as Error,
    vault::{
        commit::{self, Session},
        profile::Vault,
    },
};
use jiff::Timestamp;
use rusqlite::params;
use sillok_core::Error as Domain;

impl Vault {
    /// A stale worker result is harmless. The cursor precondition is rechecked under the write lock.
    pub fn receive(&mut self, verified: Verified, now: Timestamp) -> Result<Pinned, Error> {
        self.apply_page(verified, now, Layout::Fixed)
    }

    /// A browser's first private download may identify a reversed pair of unused defaults.
    /// Recheck the other head from the same directory round under the writer transaction.
    pub fn receive_browser(
        &mut self,
        verified: Verified,
        now: Timestamp,
        work: Option<&sillok_wire::directory::Head>,
    ) -> Result<Pinned, Error> {
        self.apply_page(verified, now, Layout::Browser(work))
    }

    fn apply_page(
        &mut self,
        verified: Verified,
        now: Timestamp,
        layout: Layout<'_>,
    ) -> Result<Pinned, Error> {
        let Verified {
            mut pin,
            page,
            next,
            events,
        } = verified;
        let mut session = Session {
            epoch: None,
            account: self.account,
            work: self.work,
            local: false,
            now,
        };
        let id = pin.scope.archive;
        let tx = match self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let current = match keys::pinned(&tx, id, self.account) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if current != Some(pin) || events.len() != page.entries.len() {
            return Err(Domain::Conflict.into());
        }
        let corrected = match assignment::resolve(
            &tx,
            layout,
            self.account,
            self.work,
            self.personal,
            pin,
            &events,
        ) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if corrected {
            session.work = id;
        }
        let mut proofs = Vec::with_capacity(page.proofs.len());
        for checkpoint in &page.proofs {
            let hash = match seal::proof(&tx, checkpoint) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            proofs.push(hash);
        }
        for ((event, role), entry) in events.into_iter().zip(page.entries) {
            session.epoch = Some(entry.object.header.scope.epoch);
            match commit::authorized(&tx, &event, session, role) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            let hash = match proofs.get(usize::from(entry.proof)) {
                Some(value) => *value,
                None => return Err(Domain::Denied.into()),
            };
            match seal::persist(&tx, &entry.object, hash) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            match receipt::record(
                &tx,
                id,
                Route::Service,
                event.id,
                Some(entry.position),
                now.as_millisecond(),
            ) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        for hash in proofs {
            match seal::prune(&tx, hash) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        let count=match tx.execute("UPDATE destination SET destination_position=?2 WHERE destination_archive_id=?1
            AND destination_kind='service' AND destination_position=?3 AND destination_generation=?4",
            params![id,next.position,pin.cursor.position,next.generation]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if count != 1 {
            return Err(Domain::Conflict.into());
        }
        match receipt::touch(&tx, id, Route::Service, now.as_millisecond()) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        if corrected {
            std::mem::swap(&mut self.work, &mut self.personal);
            self.daily_work = None;
        }
        pin.cursor = next;
        Ok(pin)
    }
}
