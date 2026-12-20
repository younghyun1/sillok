//! Restore ancestor fields before applying a late, winning destructive edit.
//! A losing title or category must never leak onto a restored item.
use super::{items, ledger};
use crate::error::SillokError as Error;
use rusqlite::{Connection, OptionalExtension, params};
use sillok_core::{
    Error as Domain,
    task::{Change, Event},
};
use uuid::Uuid;

/// The conflict decision has already verified both revisions descend from the
/// same parent. An ordinary local edit never takes this path.
pub(super) fn prepare(
    conn: &Connection,
    event: &Event,
    item: Uuid,
    base: Option<Uuid>,
) -> Result<(), Error> {
    let archive = event.archive;
    let restoring = matches!(event.change, Change::Restore { .. });
    if !restoring {
        match conn.execute(
            "UPDATE item SET item_reason=NULL WHERE item_archive_id=? AND item_id=?",
            params![archive, item],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    let Some(parent) = base else { return Ok(()) };
    if matches!(event.change, Change::Save { .. }) {
        return Ok(());
    }
    // Descend only the selected object's authenticated ancestry. A CLI
    // creation is a legacy root and has no v2 body.
    let body=match conn.query_row("WITH RECURSIVE path(id,parent,depth) AS (
        SELECT lineage_version_id,lineage_parent_id,0 FROM lineage WHERE
        lineage_archive_id=?1 AND lineage_subject_id=?2 AND lineage_kind='item' AND lineage_version_id=?3
        UNION ALL SELECT lineage_version_id,lineage_parent_id,depth+1 FROM lineage JOIN path ON parent=lineage_version_id
        WHERE lineage_archive_id=?1 AND lineage_kind='item' AND lineage_subject_id=?2 AND depth<4096)
        SELECT ledger_body FROM path JOIN ledger ON ledger_archive_id=?1 AND ledger_id=id
        WHERE ledger_label IN ('Created','Edited') ORDER BY depth LIMIT 1",
        params![archive,item,parent],|r|r.get::<_,Vec<u8>>(0)).optional() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Some(raw) = body else { return Ok(()) };
    let ancestor = match ledger::decode(&raw) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Change::Save { item: prior, .. } = ancestor.change else {
        return Err(Domain::Reference.into());
    };
    if restoring {
        match conn.execute(
            "UPDATE item SET item_reason=NULL WHERE item_archive_id=? AND item_id=?",
            params![archive, item],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    match items::save(conn, archive, ancestor.id, ancestor.recorded, &prior, false) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    if restoring {
        let deletion = match ledger::event(conn, archive, parent) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Change::Trash { reason, .. } = deletion.change else {
            return Err(Domain::Conflict.into());
        };
        match conn.execute(
            "UPDATE item SET item_reason=?,item_version=? WHERE item_archive_id=? AND item_id=?",
            params![reason, parent, archive, item],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// Metadata edits may change several related rows. A rejected remote parent
/// or deletion must never leave a partly applied branch in the projection.
/// Inactive schedules intentionally persist as evidence for later actions.
pub(super) fn project(
    conn: &Connection,
    event: &Event,
    role: sillok_core::policy::Role,
    session: super::commit::Session,
    apply: impl FnOnce(
        &Connection,
        &Event,
        sillok_core::policy::Role,
        super::commit::Session,
    ) -> Result<(), Error>,
) -> Result<(), Error> {
    if session.local
        || matches!(
            event.change,
            Change::Schedule { .. } | Change::Remind { .. } | Change::Act { .. }
        )
    {
        return apply(conn, event, role, session);
    }
    match conn.execute_batch("SAVEPOINT remote_edit") {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let result = apply(conn, event, role, session);
    if result.is_err() {
        match conn.execute_batch("ROLLBACK TO remote_edit") {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    match conn.execute_batch("RELEASE remote_edit") {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match result {
        Err(Error::Domain(Domain::Reference)) => Err(Domain::Conflict.into()),
        other => other,
    }
}
