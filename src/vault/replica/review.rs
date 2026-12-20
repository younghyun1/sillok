//! A restored history must match every service receipt the device already holds.
use super::keys::{self, Pinned};
use crate::{error::SillokError as Error, vault::profile::Vault};
use rusqlite::params;
use sillok_core::Error as Domain;
use sillok_wire::{
    directory::Head,
    download::Download,
    protocol::Cursor,
    recovery::{Mark, Restoration},
    transfer::{Delivery, Range},
};

/// This capability cannot advance a live cursor until the complete owner-signed range is verified.
pub struct Review {
    pin: Pinned,
    mark: Mark,
    end: Mark,
    generation: uuid::Uuid,
    through: i64,
}

impl Review {
    pub fn range(&self) -> Option<Range> {
        (self.mark.position < self.end.position).then_some(Range {
            generation: self.generation,
            after: self.mark.position,
            through: Some(self.end.position),
        })
    }
}

impl Vault {
    /// A new generation without this chain is never an empty archive or implicit consent to re-upload.
    pub fn review(&self, pin: Pinned, head: Head, proof: Restoration) -> Result<Review, Error> {
        let challenge = proof.record.challenge;
        if !head.accepted
            || head.scope != pin.scope
            || head.pin != pin.pin
            || head.role != pin.role
            || challenge.previous != pin.cursor.generation
            || challenge.scope != pin.scope
            || challenge.pin != pin.pin
            || challenge.generation != head.cursor.generation
            || proof.record.end.position > head.cursor.position
            || proof.record.end.position < pin.cursor.position
            || head.after > pin.cursor.position
        {
            return Err(Domain::Denied.into());
        }
        let roster = match self.roster(pin.scope) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match proof.verify(&roster) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let member = match roster.roster.member(self.account, self.device.id) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if member.after != head.after || member.since != head.since || member.role != head.role {
            return Err(Domain::Denied.into());
        }
        let mark = match proof.record.start(head.after) {
            Some(value) => value,
            None => return Err(Domain::Denied.into()),
        };
        let known=match self.conn.query_row("SELECT max(receipt_position) FROM receipt WHERE receipt_archive_id=?1 AND receipt_kind='service'",
            [pin.scope.archive],|r|r.get::<_,Option<i64>>(0)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if known.is_some_and(|pos| pos > proof.record.end.position) {
            return Err(Domain::Conflict.into());
        }
        Ok(Review {
            pin,
            mark,
            end: proof.record.end,
            generation: challenge.generation,
            through: pin.cursor.position,
        })
    }

    /// A locally supplied page must meet the same continuity and size limits as a network page.
    pub fn compare(&self, state: Review, page: Delivery) -> Result<Review, Error> {
        let range = match state.range() {
            Some(range) => range,
            None => return Err(Domain::Denied.into()),
        };
        let download = match Download::local(page, range) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        self.compare_page(state, download)
    }

    /// One indexed query per page. Compare exact sealed bytes, including independently acknowledged uploads.
    pub fn compare_page(&self, mut state: Review, download: Download) -> Result<Review, Error> {
        let (page, next) = download.into_parts();
        let cursor = Cursor {
            generation: state.generation,
            position: state.mark.position,
        };
        if page.after != cursor || page.head != state.end.position || page.entries.is_empty() {
            return Err(Domain::Denied.into());
        }
        let mut digests = Vec::with_capacity(page.entries.len());
        for row in &page.entries {
            let mut hash = blake3::Hasher::new();
            match serde_json::to_writer(&mut hash, &row.object) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            let digest = hash.finalize();
            match state.mark.push(row.position, digest.as_bytes()) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            digests.push(digest);
        }
        let mut stmt=match self.conn.prepare_cached("SELECT receipt_position,sealed_data FROM receipt
            JOIN sealed ON sealed_archive_id=receipt_archive_id AND sealed_operation=receipt_operation
            WHERE receipt_archive_id=?1 AND receipt_kind='service' AND receipt_position>?2 AND receipt_position<=?3
            ORDER BY receipt_position") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut rows = match stmt.query(params![
            state.pin.scope.archive,
            cursor.position,
            next.position
        ]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut position = cursor.position;
        loop {
            let row = match rows.next() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let Some(row) = row else {
                break;
            };
            let local = match row.get::<_, i64>(0) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if position < state.through && position.checked_add(1) != Some(local) {
                return Err(Domain::Conflict.into());
            }
            position = local;
            let index = (local - cursor.position - 1) as usize;
            let digest = match digests.get(index) {
                Some(v) => v,
                None => return Err(Domain::Denied.into()),
            };
            let raw = match row.get_ref(1) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if !matches!(raw.as_blob(),Ok(bytes) if blake3::hash(bytes)==*digest) {
                return Err(Domain::Collision.into());
            }
        }
        if position < state.through.min(next.position) {
            return Err(Domain::Conflict.into());
        }
        drop(rows);
        drop(stmt);
        Ok(state)
    }

    /// Preserve the exact previous position. All missing records still traverse normal authenticated ingestion.
    pub fn resume_generation(&mut self, state: Review) -> Result<Pinned, Error> {
        if state.mark != state.end {
            return Err(Domain::Denied.into());
        }
        let mut pin = state.pin;
        let archive = pin.scope.archive;
        let tx = match self.conn.transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let current = match keys::pinned(&tx, archive, self.account) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if current != Some(pin) {
            return Err(Domain::Conflict.into());
        }
        let count=match tx.execute("UPDATE destination SET destination_generation=?2,destination_failure=NULL
            WHERE destination_archive_id=?1 AND destination_kind='service' AND destination_generation=?3",
            params![archive,state.generation,pin.cursor.generation]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if count != 1 {
            return Err(Domain::Conflict.into());
        }
        match tx.execute("UPDATE exchange SET exchange_applied=0,exchange_acknowledged=0,exchange_peers=0 WHERE exchange_archive_id=?1",[archive]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match tx.execute(
            "UPDATE profile SET profile_generation=profile_generation+1",
            [],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        pin.cursor.generation = state.generation;
        Ok(pin)
    }
}
