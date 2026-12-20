//! Revalidate every projected schedule against the original signed fields.
use super::{integrity::invalid, ledger, plans};
use crate::error::SillokError as Error;
use rusqlite::Connection;
use sillok_core::{policy::Assignment, schedule::clock::millis, task::Change};
use uuid::Uuid;
/// No clock or current membership checks here. Historical rules can
/// reference a member who left after the revision was signed.
pub(super) fn verify(conn: &Connection) -> Result<(), Error> {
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
