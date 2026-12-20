//! Destination receipts and downloaded cursors advance independently.

use super::{
    keys::{self, Pinned},
    outbox::Route,
    seal::Sent,
};
use crate::{error::SillokError as Error, vault::profile::Vault};
use rusqlite::{Connection, params};
use sillok_core::Error as Domain;
use sillok_wire::{directory::ReceiptState, transfer::Accepted};
use uuid::Uuid;

impl Vault {
    /// An HTTP success confirms only specifically named operations in the submitted generation.
    pub fn accepted(&mut self, sent: Sent, response: Accepted, now: i64) -> Result<(), Error> {
        if sent.route != Route::Service
            || response.cursor.generation != sent.generation
            || sent.ids.len() != response.receipts.len()
        {
            return Err(Domain::Denied.into());
        }
        let tx = match self.conn.transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let active = match keys::pinned(&tx, sent.archive, self.account) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if active.is_none_or(|pin| pin.cursor.generation != sent.generation) {
            return Err(Domain::Denied.into());
        }
        for (id, receipt) in sent.ids.into_iter().zip(response.receipts) {
            if id != receipt.operation
                || receipt.position <= 0
                || receipt.position > response.cursor.position
            {
                return Err(Domain::Denied.into());
            }
            match record(
                &tx,
                sent.archive,
                sent.route,
                id,
                Some(receipt.position),
                now,
            ) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        if let Some(position) = sent.forwarded {
            match tx.execute(
                "DELETE FROM forwarding WHERE forwarding_archive_id=?1 AND forwarding_position=?2
                AND forwarding_epoch=(SELECT archive_epoch FROM archive WHERE archive_id=?1)",
                params![sent.archive, position],
            ) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        match touch(&tx, sent.archive, sent.route, now) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    /// Applied by peers is an aggregate for the exact cursor acknowledged in this request.
    pub fn acknowledged(
        &mut self,
        pin: Pinned,
        summary: ReceiptState,
        now: i64,
    ) -> Result<(), Error> {
        let id = pin.scope.archive;
        let tx = match self.conn.transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let active = match keys::pinned(&tx, id, self.account) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if active != Some(pin)
            || summary.position != pin.cursor.position
            || summary.devices < 1
            || summary.applied < 0
            || summary.applied > summary.devices
        {
            return Err(Domain::Denied.into());
        }
        match tx.execute(
            "UPDATE exchange SET exchange_applied=?2,exchange_peers=?3,exchange_acknowledged=?4
            WHERE exchange_archive_id=?1",
            params![id, summary.applied, summary.devices, summary.position],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match touch(&tx, id, Route::Service, now) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    /// Clear only transient display information. A failed exchange retains all work.
    pub fn sync_error(
        &mut self,
        id: Uuid,
        route: Route,
        code: Option<&'static str>,
    ) -> Result<(), Error> {
        let tx = match self.conn.transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let changed = match tx.execute(
            "UPDATE destination SET destination_failure=?3 WHERE destination_archive_id=?1
            AND destination_kind=?2 AND destination_failure IS NOT ?3",
            params![id, route.label(), code],
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if changed > 0 {
            match tx.execute(
                "UPDATE profile SET profile_generation=profile_generation+1",
                [],
            ) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }
}

/// A duplicate receipt is valid only for the same position. No other channel is affected.
pub(super) fn record(
    conn: &Connection,
    archive: Uuid,
    route: Route,
    id: Uuid,
    pos: Option<i64>,
    now: i64,
) -> Result<(), Error> {
    let mut statement=match conn.prepare_cached("INSERT INTO receipt VALUES(?1,?2,?3,?4,?5)
        ON CONFLICT(receipt_archive_id,receipt_kind,receipt_operation) DO UPDATE SET receipt_position=excluded.receipt_position
        WHERE receipt_position IS excluded.receipt_position") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let count = match statement.execute(params![archive, route.label(), id, pos, now]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    drop(statement);
    if count != 1 {
        return Err(Domain::Collision.into());
    }
    let mut delete = match conn.prepare_cached(
        "DELETE FROM outbox WHERE outbox_archive_id=?1 AND outbox_kind=?2 AND outbox_operation=?3",
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match delete.execute(params![archive, route.label(), id]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

pub(super) fn touch(conn: &Connection, archive: Uuid, route: Route, now: i64) -> Result<(), Error> {
    match conn.execute(
        "UPDATE destination SET destination_last_ms=?3,destination_failure=NULL
        WHERE destination_archive_id=?1 AND destination_kind=?2",
        params![archive, route.label(), now],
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
