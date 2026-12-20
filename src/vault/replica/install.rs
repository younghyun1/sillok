//! Durable signed epoch and baseline application.
use super::keys;
use crate::{
    error::SillokError as Error,
    vault::{
        archive,
        commit::{self, Session},
    },
};
use rusqlite::{Connection, params};
use sillok_core::{Error as Domain, policy::Role};
use sillok_wire::{baseline::Baseline, box_key::Key, membership::Signed};
use uuid::Uuid;
/// Install immutable public keys even for historical authors who have since left.
pub(super) fn install(conn: &Connection, doc: &Signed, key: &Key) -> Result<(), Error> {
    let scope = doc.roster.scope;
    match archive::install_key(conn, scope, key) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match keys::save(conn, doc) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    for m in &doc.roster.members {
        match archive::add_member(conn, scope, m.account, m.role, m.eligible_ms, &m.identity) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Current materializations never enter the outbox. A failed projection aborts enrollment.
pub(super) fn initialize(
    conn: &Connection,
    state: Baseline,
    session: Session,
    id: Uuid,
    issuer: Uuid,
) -> Result<(), Error> {
    for value in state.progress {
        match conn.execute(
            "INSERT INTO progress VALUES(?1,?2,?3,?4)",
            params![
                id,
                value.revision,
                value.start.as_millisecond(),
                value.amount as i64
            ],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    for pivot in state.pivots {
        let bytes = match serde_json::to_vec(&pivot.anchor) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match conn.execute(
            "INSERT INTO baseline_anchor VALUES(?1,?2,?3,?4)",
            params![id, pivot.revision, pivot.anchor.action, bytes],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    for event in state.values {
        if event.archive != id || event.author != issuer {
            return Err(Domain::Denied.into());
        }
        let inserted = match commit::authorized(conn, &event, session, Role::Owner) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if !inserted {
            return Err(Domain::Collision.into());
        }
    }
    let failed: bool = match conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM ledger WHERE ledger_archive_id=?1 AND ledger_conflict=1)",
        [id],
        |r| r.get(0),
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if failed {
        return Err(Domain::Conflict.into());
    }
    Ok(())
}
