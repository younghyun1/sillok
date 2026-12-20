//! Bind public authorization to the corresponding encrypted archive keys.

use crate::{
    error::SillokError as Error,
    vault::{archive, profile::Vault},
};
use rusqlite::{Connection, OptionalExtension, params};
use sillok_core::{
    Error as Domain,
    policy::{Role, Scope},
};
use sillok_wire::{
    box_key::Key,
    directory::Head,
    membership::{Roster, Signed},
    protocol::Cursor,
};
use uuid::Uuid;
use zeroize::Zeroizing;

/// A page must still match these values when the writer commits it.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Pinned {
    pub scope: Scope,
    pub cursor: Cursor,
    pub pin: [u8; 32],
    pub role: Role,
}

/// The key is never present in a public descriptor.
pub(super) fn secret(conn: &Connection, scope: Scope) -> Result<Key, Error> {
    let raw=match conn.query_row("SELECT archive_key_secret FROM archive_key JOIN archive ON archive_id=archive_key_archive_id
        WHERE archive_key_archive_id=?1 AND archive_key_epoch=?2 AND archive_stream_id=?3",
        params![scope.archive,scope.epoch,scope.stream],|r|r.get::<_,[u8;32]>(0)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let bytes = Zeroizing::new(raw);
    let key = match Key::read(bytes.as_ref()) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(key)
}

/// Load exactly the signed roster corresponding to an authorized epoch.
pub(super) fn roster(conn: &Connection, scope: Scope) -> Result<Signed, Error> {
    let (bytes, pin) = match conn.query_row(
        "SELECT membership_roster,membership_pin FROM membership
        WHERE membership_archive_id=?1 AND membership_epoch=?2",
        params![scope.archive, scope.epoch],
        |r| <(Vec<u8>, [u8; 32])>::try_from(r),
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let doc: Signed = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let digest = match doc.pin() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if doc.roster.scope != scope || digest != pin {
        return Err(Domain::Denied.into());
    }
    Ok(doc)
}

/// Never overwrite an installed membership. Historical signatures must remain verifiable.
pub(super) fn save(conn: &Connection, doc: &Signed) -> Result<[u8; 32], Error> {
    let scope = doc.roster.scope;
    let pin = match doc.pin() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let bytes = match serde_json::to_vec(doc) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match conn.execute(
        "INSERT INTO membership VALUES(?1,?2,?3,?4,?5)",
        params![scope.archive, scope.epoch, doc.roster.position, bytes, pin],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(pin)
}

/// An identical generation and checkpoint are required for resumption.
pub(super) fn pinned(conn: &Connection, id: Uuid, account: Uuid) -> Result<Option<Pinned>, Error> {
    let row=match conn.query_row("SELECT archive_stream_id,archive_epoch,archive_checkpoint,destination_generation,destination_position,member_role
        FROM archive JOIN destination ON destination_archive_id=archive_id AND destination_kind='service'
        JOIN member ON member_archive_id=archive_id AND member_epoch=archive_epoch AND member_account_id=?2
        WHERE archive_id=?1 AND NOT EXISTS(SELECT 1 FROM withdrawn WHERE withdrawn_archive_id=archive_id)",
        params![id,account],|r|<(Uuid,i64,[u8;32],Uuid,i64,String)>::try_from(r)).optional() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Some((stream, epoch, pin, generation, position, label)) = row else {
        return Ok(None);
    };
    let role = match archive::parse_role(&label) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(Some(Pinned {
        scope: Scope {
            archive: id,
            stream,
            epoch,
        },
        cursor: Cursor {
            generation,
            position,
        },
        pin,
        role,
    }))
}

impl Vault {
    /// Prepare a signed genesis only on an unpublished owner device.
    pub fn genesis(&mut self, id: Uuid) -> Result<Signed, Error> {
        let (scope, role) = match archive::access(&self.conn, id, self.account) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if role != Role::Owner || scope.epoch != 1 {
            return Err(Domain::Denied.into());
        }
        let exists: bool = match self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM membership WHERE membership_archive_id=?1)",
            [id],
            |r| r.get(0),
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if exists {
            let doc = match roster(&self.conn, scope) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            match doc.genesis(self.account, &self.device.identity()) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            return Ok(doc);
        }
        let doc = match Signed::create(
            Roster::root(scope, self.account, &self.device),
            &self.device,
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let tx = match self.conn.transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let pin = match save(&tx, &doc) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match tx.execute(
            "UPDATE archive SET archive_checkpoint=?2 WHERE archive_id=?1",
            params![id, pin],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(doc)
    }

    /// Reconcile a prior publish even if the success response was lost.
    pub fn bind(&mut self, head: Head) -> Result<(), Error> {
        let id = head.scope.archive;
        let (scope, role) = match archive::access(&self.conn, id, self.account) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if scope != head.scope
            || !head.accepted
            || role != Role::Owner
            || role != head.role
            || head.after != 0
            || head.cursor.generation.is_nil()
        {
            return Err(Domain::Denied.into());
        }
        let doc = match roster(&self.conn, scope) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match doc.genesis(self.account, &self.device.identity()) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let digest = match doc.pin() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if head.pin != digest {
            return Err(Domain::Denied.into());
        }
        let tx = match self.conn.transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match connect(&tx, head) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match queue(&tx, id, "service") {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    /// A missing result denotes an invitation or a local-only archive.
    pub fn pin(&self, id: Uuid) -> Result<Option<Pinned>, Error> {
        pinned(&self.conn, id, self.account)
    }

    /// Obtain a signed checkpoint for publication and validation outside the writer.
    pub fn roster(&self, scope: Scope) -> Result<Signed, Error> {
        roster(&self.conn, scope)
    }
}

/// Register one independent cursor at the authorized history boundary.
pub(super) fn connect(conn: &Connection, head: Head) -> Result<(), Error> {
    let count=match conn.execute("INSERT INTO destination(destination_archive_id,destination_kind,destination_uri,destination_generation,destination_position,destination_strict)
        SELECT ?1,'service',connection_origin,?2,?3,connection_strict FROM connection WHERE connection_id=1",
        params![head.scope.archive,head.cursor.generation,head.after]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if count != 1 {
        return Err(Domain::Denied.into());
    }
    match conn.execute(
        "INSERT INTO exchange(exchange_archive_id) VALUES(?1)",
        [head.scope.archive],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute(
        "UPDATE profile SET profile_generation=profile_generation+1",
        [],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Enqueue earlier offline work with its original operation identifiers and sequence.
pub(crate) fn queue(conn: &Connection, id: Uuid, kind: &str) -> Result<(), Error> {
    match conn.execute("INSERT INTO outbox SELECT ledger_archive_id,?2,ledger_id,ledger_priority,ledger_sequence,0
        FROM ledger WHERE ledger_archive_id=?1 AND ledger_local=1
        AND EXISTS(SELECT 1 FROM destination WHERE destination_archive_id=?1 AND destination_kind=?2)
        AND NOT EXISTS(SELECT 1 FROM receipt WHERE receipt_archive_id=?1 AND receipt_kind=?2 AND receipt_operation=ledger_id)
        AND NOT EXISTS(SELECT 1 FROM isolated WHERE isolated_archive_id=?1 AND isolated_operation_id=ledger_id)
        ON CONFLICT DO NOTHING",params![id,kind]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
