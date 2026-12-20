//! Remove stale authorization, quarantine conflicting intent, and withdraw pending notification handles.

use crate::{
    error::SillokError as Error,
    vault::{ledger, profile::Vault},
};
use jiff::Timestamp;
use rusqlite::{Connection, params};
use sillok_core::{Error as Domain, policy::Role};
use uuid::Uuid;

impl Vault {
    /// Reconcile only a successful, complete enumeration. Never infer withdrawals from a timeout.
    pub fn reconcile(&mut self, streams: &[Uuid], now: Timestamp) -> Result<Vec<Uuid>, Error> {
        match self.reconcile_offers(streams) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let mut missing = Vec::new();
        let mut blocked = Vec::new();
        {
            let mut stmt=match self.conn.prepare_cached("SELECT archive_id,archive_stream_id,withdrawn_archive_id IS NOT NULL
                FROM archive JOIN destination ON destination_archive_id=archive_id AND destination_kind='service'
                LEFT JOIN withdrawn ON withdrawn_archive_id=archive_id LIMIT 257") {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let rows = match stmt.query_map([], |r| <(Uuid, Uuid, bool)>::try_from(r)) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            for row in rows {
                let (id, stream, withdrawn) = match row {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                if withdrawn {
                    blocked.push(id);
                } else if !streams.contains(&stream) {
                    missing.push(id);
                }
            }
        }
        for id in missing {
            match self.withdraw(id, now) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            blocked.push(id);
        }
        Ok(blocked)
    }

    /// Only a successful authenticated enumeration can remove access. Offline errors never reach here.
    pub fn withdraw(&mut self, id: Uuid, now: Timestamp) -> Result<(), Error> {
        let tx = match self.conn.transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let inserted = match tx.execute(
            "INSERT INTO withdrawn VALUES(?1,?2) ON CONFLICT DO NOTHING",
            params![id, now.as_millisecond()],
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if inserted == 0 {
            return Ok(());
        }
        match tx.execute(
            "INSERT OR IGNORE INTO isolated SELECT outbox_archive_id,outbox_operation,'removed',?2
            FROM outbox WHERE outbox_archive_id=?1",
            params![id, now.as_millisecond()],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match super::isolation::review(&tx, id) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match tx.execute("DELETE FROM outbox WHERE outbox_archive_id=?1", [id]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match tx.execute(
            "DELETE FROM member WHERE member_archive_id=?1 AND member_account_id=?2
            AND member_epoch=(SELECT archive_epoch FROM archive WHERE archive_id=?1)",
            params![id, self.account],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match tx.execute(
            "UPDATE destination SET destination_failure='removed' WHERE destination_archive_id=?1",
            [id],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match crate::vault::drafts::withdraw(&tx, id) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match cancel(&tx, id) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match ledger::finish(&tx, id, Uuid::nil(), None, now, false) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    /// Remove withdrawn or expired invitations without posting a refusal to another user.
    pub fn reconcile_offers(&mut self, streams: &[Uuid]) -> Result<(), Error> {
        if streams.len() > 256 {
            return Err(Domain::Limit.into());
        }
        let tx = match self.conn.transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut stale = Vec::new();
        {
            let mut stmt = match tx.prepare("SELECT invitation_stream_id FROM invitation LIMIT 257")
            {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let rows = match stmt.query_map([], |r| r.get::<_, Uuid>(0)) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            for row in rows {
                let id = match row {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                if !streams.contains(&id) {
                    stale.push(id);
                }
            }
        }
        for stream in &stale {
            match tx.execute(
                "DELETE FROM invitation WHERE invitation_stream_id=?1",
                [stream],
            ) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        if !stale.is_empty() {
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

fn cancel(conn: &Connection, id: Uuid) -> Result<(), Error> {
    match conn.execute("DELETE FROM deadline WHERE deadline_archive_id=?1", [id]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute(
        "UPDATE delivery SET delivery_state='cancel' WHERE delivery_archive_id=?1
        AND delivery_state IN ('reserved','claimed','submitted','failed')",
        [id],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// A sealed object may already have reached Git. Preserve it verbatim for manual reconciliation.
/// Fresh permitted edits remain queued and will use the newly installed key.
pub(super) fn fence(
    conn: &Connection,
    id: Uuid,
    role: Role,
    now: Timestamp,
    shared: bool,
) -> Result<bool, Error> {
    if role == Role::Viewer {
        match cancel(conn, id) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let editor = role >= Role::Editor;
    let participant = role >= Role::Participant;
    let count=match conn.execute("INSERT OR IGNORE INTO isolated SELECT outbox_archive_id,outbox_operation,'epoch_changed',?2
        FROM outbox JOIN ledger ON ledger_archive_id=outbox_archive_id AND ledger_id=outbox_operation
        LEFT JOIN sealed ON sealed_archive_id=outbox_archive_id AND sealed_operation=outbox_operation
        WHERE outbox_archive_id=?1 AND outbox_kind='service' AND (sealed_operation IS NOT NULL OR ?3=0
        OR (?4=0 AND (ledger_body IS NULL OR json_extract(CAST(ledger_body AS TEXT),'$.change.type')<>'act')))",
        params![id,now.as_millisecond(),participant,editor]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let changed = shared && count > 0;
    if changed {
        match super::isolation::suffix(conn, id, now.as_millisecond()) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    match conn.execute(
        "DELETE FROM outbox WHERE outbox_archive_id=?1 AND EXISTS(SELECT 1 FROM isolated
        WHERE isolated_archive_id=?1 AND isolated_operation_id=outbox_operation)",
        [id],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(changed)
}

/// Promotion re-arms previously inert reminders in the same transaction as the role update.
/// Page by key so memory stays bounded even for a large shared list.
pub(in crate::vault) fn enable(
    conn: &Connection,
    archive: Uuid,
    account: Uuid,
    now: Timestamp,
) -> Result<(), Error> {
    use crate::vault::deadlines;
    use sillok_core::client::Ref;
    let mut after = Uuid::nil();
    let mut stmt = match conn.prepare_cached(
        "SELECT preference_item_id FROM preference WHERE preference_archive_id=?1
        AND preference_enabled=1 AND preference_item_id>?2 ORDER BY preference_item_id LIMIT 32",
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    loop {
        let rows = match stmt.query_map(params![archive, after], |row| row.get::<_, Uuid>(0)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let items = match rows.collect::<rusqlite::Result<Vec<_>>>() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        for &item in &items {
            match deadlines::refresh(conn, Ref { archive, item }, account, now, false) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            after = item;
        }
        if items.len() < 32 {
            return Ok(());
        }
    }
}
