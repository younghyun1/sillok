//! Apply authorized changes and recompute only the affected reminder.
use super::{commit::Session, group, items, outcomes, plans, work};
use crate::error::SillokError as Error;
use rusqlite::{Connection, params};
use sillok_core::{
    Error as Domain,
    client::Ref,
    policy::Role,
    task::{Change, Event},
};

/// Project inside the same transaction as the immutable journal entry.
pub(super) fn apply(
    conn: &Connection,
    event: &Event,
    role: Role,
    session: Session,
) -> Result<(), Error> {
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
