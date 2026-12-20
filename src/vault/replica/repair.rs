//! The exclusive owner exports an authenticated receipt history and the missing sealed suffix.

use super::keys::Pinned;
use crate::{
    error::SillokError as Error,
    vault::{files, profile::Vault},
};
use rusqlite::params;
use sillok_core::{Error as Domain, policy::Role};
use sillok_wire::{
    OBJECT_LIMIT, VERSION,
    recovery::{Challenge, Mark, Record, Restoration},
};
use std::{
    collections::BTreeSet,
    io::{BufWriter, Write},
    path::Path,
};
use uuid::Uuid;

impl Vault {
    /// Only committed service receipts count. Never promote a Git-only, rejected or pending write.
    fn commitment(&self, challenge: Challenge, pin: Pinned) -> Result<Restoration, Error> {
        if pin.scope != challenge.scope
            || pin.pin != challenge.pin
            || pin.cursor.generation != challenge.previous
            || pin.role != Role::Owner
            || pin.cursor.position < challenge.restored
        {
            return Err(Domain::Denied.into());
        }
        let id = pin.scope.archive;
        let roster = match self.roster(pin.scope) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut cuts = BTreeSet::new();
        for peer in &roster.roster.members {
            cuts.insert(peer.after);
        }
        let mut end = Mark::default();
        let mut starts = vec![end];
        let mut stmt=match self.conn.prepare("SELECT receipt_position,sealed_data FROM receipt
            JOIN sealed ON sealed_archive_id=receipt_archive_id AND sealed_operation=receipt_operation
            WHERE receipt_archive_id=?1 AND receipt_kind='service' AND receipt_position IS NOT NULL
            ORDER BY receipt_position") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut rows = match stmt.query([id]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        loop {
            let row = match rows.next() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let Some(row) = row else {
                break;
            };
            let position = match row.get(0) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let raw = match row.get_ref(1) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let bytes = match raw.as_blob() {
                Ok(value) => value,
                Err(_) => return Err(Domain::Denied.into()),
            };
            match end.push(position, blake3::hash(bytes).as_bytes()) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            if cuts.contains(&position) {
                starts.push(end);
            }
        }
        drop(rows);
        drop(stmt);
        if end.position != pin.cursor.position {
            return Err(Domain::Conflict.into());
        }
        let record = Record {
            version: VERSION,
            challenge,
            device: self.device.id,
            account: self.account,
            starts,
            end,
        };
        match record.approve(&roster, &self.device) {
            Ok(value) => Ok(value),
            Err(error) => Err(error.into()),
        }
    }

    /// The secret database stays local. Even an operator cannot extract an unconfirmed draft.
    pub fn repair(&self, challenge: Challenge, output: &Path) -> Result<Mark, Error> {
        match crate::vault::locations::separate(self.path(), output, "repair_path") {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let pin = match self.pin(challenge.scope.archive) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Some(pin) = pin else {
            return Err(Domain::Reference.into());
        };
        let attestation = match self.commitment(challenge, pin) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut file = match tempfile::NamedTempFile::new_in(files::parent(output)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut writer = BufWriter::new(file.as_file_mut());
        let header = match serde_json::to_vec(&attestation) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match frame(&mut writer, &header, 65536) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match self.suffix(
            challenge.scope.archive,
            challenge.restored,
            attestation.record.end.position,
            &mut writer,
        ) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match writer.flush() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        drop(writer);
        match files::publish(file, output, false) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(attestation.record.end)
    }

    /// Stream the original ciphertext and checkpoint. The package format is independent of HTTP pagination.
    fn suffix(
        &self,
        archive: Uuid,
        after: i64,
        through: i64,
        writer: &mut impl Write,
    ) -> Result<(), Error> {
        let mut stmt=match self.conn.prepare("SELECT receipt_position,artifact_proof,sealed_data FROM receipt
            JOIN sealed ON sealed_archive_id=receipt_archive_id AND sealed_operation=receipt_operation
            JOIN witness ON witness_archive_id=sealed_archive_id AND witness_operation_id=sealed_operation
            JOIN artifact ON artifact_hash=witness_hash
            WHERE receipt_archive_id=?1 AND receipt_kind='service' AND receipt_position>?2
            ORDER BY receipt_position") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut rows = match stmt.query(params![archive, after]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut expected = after;
        loop {
            let row = match rows.next() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let Some(row) = row else {
                break;
            };
            let position = match row.get::<_, i64>(0) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if expected.checked_add(1) != Some(position) {
                return Err(Domain::Conflict.into());
            }
            expected = position;
            for (field, max) in [(1, 65536), (2, OBJECT_LIMIT)] {
                let raw = match row.get_ref(field) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                let bytes = match raw.as_blob() {
                    Ok(value) => value,
                    Err(_) => return Err(Domain::Denied.into()),
                };
                match frame(writer, bytes, max) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
            }
        }
        if expected != through {
            return Err(Domain::Conflict.into());
        }
        Ok(())
    }
}

/// A fixed big-endian length and one bounded canonical JSON document per frame.
fn frame(writer: &mut impl Write, bytes: &[u8], limit: usize) -> Result<(), Error> {
    if bytes.is_empty() || bytes.len() > limit {
        return Err(Domain::Limit.into());
    }
    match writer.write_all(&(bytes.len() as u32).to_be_bytes()) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match writer.write_all(bytes) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
