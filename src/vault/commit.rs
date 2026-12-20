//! Single write lane. IPC, notification actions and incoming replication share validation.

use super::{archive, group, items, ledger, outcomes, plans, profile::Vault, work};
use crate::error::SillokError as Error;
use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use sillok_core::{
    Error as Domain,
    client::{Mutation, Ref},
    policy::Role,
    task::{Change, Event},
};
use uuid::Uuid;

#[derive(Copy, Clone)]
pub(crate) struct Session {
    pub account: Uuid,
    pub work: Uuid,
    pub now: Timestamp,
    pub local: bool,
    /// Historical roster that authorized an imported record. Local operations use the live roster.
    pub epoch: Option<i64>,
}

impl Vault {
    /// One command can affect up to 128 objects within one archive, atomically.
    pub fn commit(
        &mut self,
        archive: Uuid,
        commands: Vec<Mutation>,
        now: Timestamp,
    ) -> Result<i64, Error> {
        if commands.is_empty() || commands.len() > 128 {
            return Err(Domain::Limit.into());
        }
        let session = Session {
            account: self.account,
            work: self.work,
            now,
            local: true,
            epoch: None,
        };
        let tx = match self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        for command in commands {
            if matches!(command.change, Change::Legacy { .. }) {
                return Err(Domain::Denied.into());
            }
            let mut event = Event {
                id: command.id,
                archive,
                work: None,
                recorded: now,
                author: self.account,
                change: command.change,
            };
            if archive == session.work {
                match super::mirror::stamp(&tx, &mut event) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
            }
            match super::preferences::prepare(&tx, &mut event) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            match apply(&tx, &event, session) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        self.generation()
    }

    /// A device mute is local. Re-enabling never changes the shared revision.
    pub fn mute(&mut self, key: Ref, muted: bool, now: Timestamp) -> Result<(), Error> {
        let tx = match self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match archive::access(&tx, key.archive, self.account) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let sql = if muted {
            "INSERT OR IGNORE INTO muted VALUES(?1,?2)"
        } else {
            "DELETE FROM muted WHERE muted_archive_id=?1 AND muted_item_id=?2"
        };
        match tx.execute(sql, params![key.archive, key.item]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match plans::refresh(&tx, key, self.account, now, true) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match ledger::finish(&tx, key.archive, Uuid::nil(), Some(key.item), now, false) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }
}

/// Return false for a byte-equivalent already committed request.
pub(crate) fn apply(conn: &Connection, event: &Event, session: Session) -> Result<bool, Error> {
    let (_, role) = match archive::access(conn, event.archive, event.author) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    authorized(conn, event, session, role)
}

/// Historical replay is authorized by the verified signer and epoch, even after the signer leaves.
pub(crate) fn authorized(
    conn: &Connection,
    event: &Event,
    session: Session,
    role: Role,
) -> Result<bool, Error> {
    if event.id.is_nil() || event.archive.is_nil() || event.author.is_nil() {
        return Err(Domain::Invalid("event identity").into());
    }
    if event.work.is_some()
        && !(event.archive == session.work
            && matches!(
                event.change,
                Change::Save { .. } | Change::Trash { .. } | Change::Restore { .. }
            ))
    {
        return Err(Domain::Denied.into());
    }
    if !role.allows(event.change.class()) {
        return Err(Domain::Denied.into());
    }
    if !session.local || event.author != session.account {
        match archive::access(conn, event.archive, session.account) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    if session.local {
        // The local receipt time can differ on a retry with a stable request ID.
        let old = match conn
            .query_row(
                "SELECT ledger_body FROM ledger WHERE ledger_archive_id=?1 AND ledger_id=?2",
                params![event.archive, event.id],
                |r| r.get::<_, Option<Vec<u8>>>(0),
            )
            .optional()
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match old {
            Some(Some(bytes)) => {
                let previous = match ledger::decode(&bytes) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                if previous.author == event.author && previous.change == event.change {
                    return Ok(false);
                }
                return Err(Domain::Collision.into());
            }
            Some(None) => return Err(Domain::Collision.into()),
            None => {}
        }
    }
    if let Change::Legacy { canonical } = &event.change {
        if session.local || event.archive != session.work {
            return Err(Domain::Denied.into());
        }
        return work::incoming(conn, event, canonical, session);
    }
    let inserted = match ledger::log(conn, event, session.local) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if !inserted {
        return Ok(false);
    }
    match super::lineage::track(conn, event) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let applied = super::fork::project(conn, event, role, session, project);
    match applied {
        Ok(()) => {}
        Err(Error::Domain(Domain::Conflict)) if !session.local => {
            match ledger::flag(conn, event.archive, event.id) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        Err(error) => return Err(error),
    }
    match ledger::finish(
        conn,
        event.archive,
        event.id,
        event.change.item(),
        session.now,
        session.local,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(true)
}

/// Validate a change before applying its projections. A stale local form fails atomically.
fn project(conn: &Connection, event: &Event, role: Role, session: Session) -> Result<(), Error> {
    match &event.change {
        Change::Group { .. }
        | Change::Ungroup { .. }
        | Change::Filter { .. }
        | Change::Forget { .. } => return group::apply(conn, event, session.local),
        Change::Save { .. } | Change::Trash { .. } | Change::Restore { .. } => {
            if event.archive == session.work {
                match work::mirror(conn, event, session.local) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
            } else {
                match items::apply(conn, event, session.local) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
            }
        }
        Change::Schedule { .. } | Change::Remind { .. } => {
            match plans::apply(conn, event, session) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        Change::Act { action } => match outcomes::apply(conn, event, action, role, session) {
            Ok(_) => {}
            Err(error) => return Err(error),
        },
        Change::Legacy { .. } => return Err(Domain::Denied.into()),
    }
    if let Some(item) = event.change.item() {
        let key = Ref {
            archive: event.archive,
            item,
        };
        let withdraw = match &event.change {
            Change::Save { item, .. } => item.status == sillok_core::task::Status::Completed,
            Change::Act { action } => {
                // Local delivery handles are account-specific. A remote personal check-in
                // or snooze must not withdraw or move another person's notification.
                if action.key.member.is_some_and(|id| id != session.account)
                    || (matches!(action.outcome, sillok_core::action::Outcome::Snooze { .. })
                        && action.actor != session.account
                        && action.supersedes.is_none())
                {
                    return Ok(());
                }
                {
                    let slot = match serde_json::to_vec(&action.slot) {
                        Ok(value) => value,
                        Err(error) => return Err(error.into()),
                    };
                    match conn.execute("UPDATE delivery SET delivery_state='cancel' WHERE delivery_archive_id=?1 AND delivery_item_id=?2 AND delivery_revision=?3 AND delivery_slot=?4 AND delivery_state IN ('reserved','claimed','submitted','failed')",
                        params![key.archive,key.item,action.key.revision,slot]) {
                        Ok(_) => {}
                        Err(error) => return Err(error.into()),
                    }
                }
                false
            }
            _ => true,
        };
        match plans::refresh(conn, key, session.account, session.now, withdraw) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}
