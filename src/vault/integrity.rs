//! Full offline verification for an explicit doctor or recovery drill.
//! Never run historical signature verification on the normal launch path.
use super::{
    accelerators, audit_members, audit_outcomes, ledger, lineage, plans, profile::Vault, schema,
    signed_history,
};
use crate::{error::SillokError as Error, storage::sqlite::doctor};
use rusqlite::Connection;
use sillok_core::{
    policy::Assignment,
    schedule::clock::millis,
    task::{Change, Event},
};
use uuid::Uuid;

/// Keep titles, diagnostics and key material out of read errors.
pub(super) fn invalid() -> Error {
    Error::datashape(
        "vault_projection",
        "Vault history, authorization or projections disagree.",
    )
}

/// Keep the relational checks and all streaming comparisons on one snapshot.
pub(super) fn verify(vault: &Vault) -> Result<(), Error> {
    let tx = match vault.conn.unchecked_transaction() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match compare(&tx, vault) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match tx.commit() {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// The caller owns the read snapshot or isolated verification savepoint.
pub(super) fn compare(conn: &Connection, vault: &Vault) -> Result<(), Error> {
    match schema::verify(conn, vault.profile()) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match accelerators::verify(conn) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let broken = match conn.query_row(
        include_str!("../../migrations/vault/0004/audit.sql"),
        [vault.work],
        |row| row.get::<_, bool>(0),
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if broken {
        return Err(invalid());
    }
    let report = match doctor::compare(conn) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if !report.valid() {
        return Err(Error::datashape(
            "work_mismatch",
            "Work differs from its event history",
        ));
    }
    match events(conn, vault.work) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match schedules(conn) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match audit_outcomes::verify(conn, vault.account) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match audit_members::verify(conn, vault) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match signed_history::verify(conn) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(())
}

/// Decode each native mutation exactly once for the primary ledger indexes.
/// The original Work bytes have already passed the legacy replay.
fn events(conn: &Connection, work: Uuid) -> Result<(), Error> {
    let mut scan=match conn.prepare("SELECT ledger_archive_id,ledger_id,ledger_author_id,ledger_item_id,ledger_recorded_ms,
        ledger_activity_ms,ledger_priority,ledger_label,ledger_body,lineage_kind,lineage_subject_id,lineage_parent_id,lineage_enabled,
        preference_item_id,preference_enabled
        FROM ledger LEFT JOIN lineage ON lineage_archive_id=ledger_archive_id AND lineage_version_id=ledger_id
        LEFT JOIN preference ON preference_archive_id=ledger_archive_id AND preference_version=ledger_id
        WHERE ledger_body IS NOT NULL") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match scan.query([]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    loop {
        let next = match rows.next() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let Some(row) = next else { return Ok(()) };
        let (
            archive,
            id,
            author,
            item,
            recorded,
            actual,
            urgent,
            label,
            data,
            kind,
            subject,
            parent,
            enabled,
            reminder,
            active,
        ) = match <(
            Uuid,
            Uuid,
            Uuid,
            Option<Uuid>,
            i64,
            i64,
            bool,
            String,
            Vec<u8>,
            Option<String>,
            Option<Uuid>,
            Option<Uuid>,
            Option<bool>,
            Option<Uuid>,
            Option<bool>,
        )>::try_from(row)
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let event = match ledger::decode(&data) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let change = &event.change;
        let activity = match (change, event.work) {
            (Change::Act { action }, None)
                if action.id == id && action.actor == author && action.key.archive == archive =>
            {
                action.at
            }
            (Change::Act { .. } | Change::Legacy { .. }, _) => return Err(invalid()),
            (Change::Save { .. } | Change::Trash { .. } | Change::Restore { .. }, Some(stamp))
                if archive == work && stamp.at <= event.recorded =>
            {
                stamp.at
            }
            (_, Some(_)) => return Err(invalid()),
            (_, None) => event.recorded,
        };
        if event.archive != archive
            || event.id != id
            || event.author != author
            || item != change.item()
            || millis(event.recorded) != recorded
            || millis(activity) != actual
            || label != ledger::label(change)
            || change.urgent() != urgent
        {
            return Err(invalid());
        }
        let edge = match (kind.as_deref(), subject, enabled) {
            (Some(kind), Some(subject), Some(active)) => Some((kind, subject, parent, active)),
            (None, None, None) if parent.is_none() => None,
            _ => return Err(invalid()),
        };
        if edge != lineage::link(change) {
            return Err(invalid());
        }
        if let Some(target) = reminder
            && !matches!(change,Change::Remind{item,settings,..} if *item==target && Some(settings.enabled)==active)
        {
            return Err(invalid());
        }
        match validate(&event) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
}

/// Check field constraints independently of whether this branch currently wins.
fn validate(event: &Event) -> Result<(), Error> {
    match &event.change {
        Change::Save { item, .. } => match item.validate() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        },
        Change::Remind { settings, .. }
            if settings.quiet.is_some_and(|hours| hours.start == hours.end) =>
        {
            return Err(invalid());
        }
        _ => {}
    }
    Ok(())
}

/// No clock or current membership checks here. Historical rules can
/// reference a member who left after the revision was signed.
fn schedules(conn: &Connection) -> Result<(), Error> {
    let mut scan=match conn.prepare("SELECT schedule_item_id,schedule_parent,schedule_boundary_ms,schedule_enabled,schedule_zone,
        schedule_assignee,schedule_frequency,ledger_body,archive_kind='shared'
        FROM schedule JOIN ledger ON ledger_archive_id=schedule_archive_id AND ledger_id=schedule_revision
        JOIN archive ON archive_id=schedule_archive_id") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match scan.query([]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    loop {
        let next = match rows.next() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let Some(row) = next else { return Ok(()) };
        let (subject, parent, time, enabled, zone, actor, frequency, bytes, shared) = match <(
            Uuid,
            Option<Uuid>,
            i64,
            bool,
            Option<String>,
            Option<Uuid>,
            Option<String>,
            Vec<u8>,
            bool,
        )>::try_from(
            row
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let event = match ledger::decode(&bytes) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Change::Schedule { item, base, plan } = event.change else {
            return Err(invalid());
        };
        if subject != item || parent != base || enabled != plan.is_some() {
            return Err(invalid());
        }
        if let Some(plan) = plan {
            match plan.validate(shared) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            let member = match plan.assignment {
                Assignment::Member(value) => Some(value),
                _ => None,
            };
            if time != millis(plan.from)
                || zone.as_deref() != Some(plan.rule.zone.as_str())
                || frequency.as_deref() != Some(plans::label(&plan.rule.cadence))
                || member != actor
            {
                return Err(invalid());
            }
        } else if zone.is_some()
            || actor.is_some()
            || frequency.is_some()
            || time != millis(event.recorded)
        {
            return Err(invalid());
        }
    }
}
