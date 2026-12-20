//! Verify a checkpoint once per group and open its sealed events against
//! authenticated historical membership, even after the device lost access.
use super::{integrity::invalid, ledger};
use crate::error::SillokError as Error;
use rusqlite::{Connection, Row};
use sillok_core::{
    policy::{Role, Scope},
    task::Change,
};
use sillok_wire::{
    box_key::Key, checkpoint::Checkpoint, device::Identity, envelope::Envelope, membership::Signed,
};
use uuid::Uuid;
use zeroize::Zeroizing;

/// One bounded batch without an in-memory map of signers or ciphertexts.
struct Batch {
    hash: [u8; 32],
    proof: Checkpoint,
    key: Key,
    public: Identity,
    author: Uuid,
    role: Role,
}

/// Decode only borrowed SQLite blobs. An invalid column type is a mismatch.
fn decode<T: serde::de::DeserializeOwned>(row: &Row<'_>, column: usize) -> Result<T, Error> {
    let data = match row.get_ref(column) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let raw = match data.as_blob() {
        Ok(value) => value,
        Err(_) => return Err(invalid()),
    };
    let parsed = match serde_json::from_slice(raw) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(parsed)
}

impl Batch {
    /// The signed roster was separately checked against the archive pin.
    fn read(row: &Row<'_>, scope: Scope, hash: [u8; 32]) -> Result<Self, Error> {
        let data = match row.get_ref(5) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let raw = match data.as_blob() {
            Ok(value) => value,
            Err(_) => return Err(invalid()),
        };
        if blake3::hash(raw).as_bytes() != &hash {
            return Err(invalid());
        }
        let proof = match serde_json::from_slice::<Checkpoint>(raw) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let doc = match decode::<Signed>(row, 6) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if doc.roster.scope != scope {
            return Err(invalid());
        }
        let Some(author) = doc
            .roster
            .members
            .into_iter()
            .find(|m| m.identity.device == proof.signer)
        else {
            return Err(invalid());
        };
        match proof.verify(&author.identity, scope) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let secret = match row.get::<_, [u8; 32]>(7) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let secret = Zeroizing::new(secret);
        let key = match Key::read(secret.as_ref()) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
            hash,
            proof,
            key,
            public: author.identity,
            author: author.account,
            role: author.role,
        })
    }

    /// Compare the decrypted content with the original legacy bytes or
    /// the typed local mutation, including its writer's observation.
    fn check(&self, row: &Row<'_>, scope: Scope) -> Result<(), Error> {
        let object = match decode::<Envelope>(row, 8) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match self.proof.covers(&object) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let event = match object.open(&self.public, self.author, scope, self.role, &self.key) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let id = match row.get::<_, Uuid>(4) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let author = match row.get::<_, Uuid>(9) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let time = match row.get::<_, i64>(10) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if event.id != id || event.author != author || event.recorded.as_millisecond() != time {
            return Err(invalid());
        }
        match &event.change {
            Change::Legacy { canonical } => {
                let data = match row.get_ref(12) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                if event.work.is_some() || !matches!(data.as_str(),Ok(value) if value==canonical) {
                    return Err(invalid());
                }
            }
            _ => {
                let data = match row.get_ref(11) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                let raw = match data.as_blob() {
                    Ok(value) => value,
                    Err(_) => return Err(invalid()),
                };
                let stored = match ledger::decode(raw) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                if stored != event {
                    return Err(invalid());
                }
            }
        }
        Ok(())
    }
}

/// Walk the witness hash index in place. Sorting encrypted objects into
/// a temporary table would multiply peak memory on a large Work archive.
pub(super) fn verify(conn: &Connection) -> Result<(), Error> {
    let missing=match conn.query_row("SELECT EXISTS(SELECT 1 FROM sealed LEFT JOIN witness
        ON witness_archive_id=sealed_archive_id AND witness_operation_id=sealed_operation
        LEFT JOIN membership ON membership_archive_id=sealed_archive_id AND membership_epoch=sealed_epoch
        WHERE witness_hash IS NULL OR membership_epoch IS NULL)
        OR EXISTS(SELECT 1 FROM artifact WHERE NOT EXISTS(SELECT 1 FROM witness WHERE witness_hash=artifact_hash))",
        [],|r|r.get::<_,bool>(0)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if missing {
        return Err(invalid());
    }
    let mut scan=match conn.prepare("SELECT witness_hash,archive_id,archive_stream_id,sealed_epoch,sealed_operation,
        artifact_proof,membership_roster,archive_key_secret,sealed_data,ledger_author_id,ledger_recorded_ms,ledger_body,event_json
        FROM witness INDEXED BY witness_hash_idx
        CROSS JOIN artifact ON artifact_hash=witness_hash
        CROSS JOIN sealed ON sealed_archive_id=witness_archive_id AND sealed_operation=witness_operation_id
        CROSS JOIN archive ON archive_id=sealed_archive_id
        CROSS JOIN membership ON membership_archive_id=archive_id AND membership_epoch=sealed_epoch
        CROSS JOIN archive_key ON archive_key_archive_id=archive_id AND archive_key_epoch=sealed_epoch
        CROSS JOIN ledger ON ledger_archive_id=archive_id AND ledger_id=sealed_operation
        LEFT JOIN event ON event_id=ledger_legacy_id ORDER BY witness_hash") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match scan.query([]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut batch: Option<Batch> = None;
    loop {
        let next = match rows.next() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let Some(row) = next else { return Ok(()) };
        let hash = match row.get::<_, [u8; 32]>(0) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let archive = match row.get(1) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let stream = match row.get(2) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let epoch = match row.get(3) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let scope = Scope {
            archive,
            stream,
            epoch,
        };
        if !batch.as_ref().is_some_and(|prior| prior.hash == hash) {
            let group = match Batch::read(row, scope, hash) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            batch = Some(group);
        }
        let Some(group) = &batch else {
            return Err(invalid());
        };
        match group.check(row, scope) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
}
