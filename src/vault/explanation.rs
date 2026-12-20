//! Small, local explanations for one authorized inspector. Do not put callback handles in a view.
use super::{archive, profile::Vault};
use crate::error::SillokError as Error;
use jiff::{Timestamp, tz::TimeZone};
use rusqlite::{Connection, OptionalExtension, params};
use sillok_core::{
    Error as Domain,
    client::{Detail, Ref},
    policy::{Assignment, Role},
    schedule::{description::cadence, slot::Slot},
    task::Status,
};
use uuid::Uuid;

impl Vault {
    /// Inspect current rules, durable local deliveries and the most recent sync receipt together.
    /// Projection updates and bulk edits still load just the item, without these display queries.
    pub(crate) fn inspect_item(&self, key: Ref, now: Timestamp) -> Result<Detail, Error> {
        let (_, role) = match archive::access(&self.conn, key.archive, self.account) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut detail = match super::detail::load(&self.conn, key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Some(plan) = detail.plan.as_ref() else {
            return Ok(detail);
        };
        let zone = match plan.rule.validate() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut lines = vec![format!("{} · {}", cadence(&plan.rule), plan.rule.zone)];
        let assignment = match plan.assignment {
            Assignment::Anyone => "One completion closes this time for everyone.",
            Assignment::Member(id) if id == self.account => "Assigned to you.",
            Assignment::Member(_) => "Assigned to another member.",
            Assignment::Each => "Each member records this time separately.",
        };
        lines.push(assignment.into());
        if let Some(hours) = detail.reminder.quiet {
            let end = if detail.reminder.defer {
                "defer until quiet hours end"
            } else {
                "suppress alerts"
            };
            lines.push(format!(
                "Quiet {} to {} · {end}.",
                hours.start.strftime("%H:%M"),
                hours.end.strftime("%H:%M")
            ));
        }
        let reason = if detail.reason.is_some() {
            Some("In Trash. Future requests are canceled.")
        } else if detail.item.status == Status::Completed {
            Some("Closed. No more alerts.")
        } else if !detail.reminder.enabled {
            Some("Reminders are off on all devices once synced.")
        } else if detail.muted {
            Some("Muted for this series on this device.")
        } else if role == Role::Viewer
            || matches!(plan.assignment,Assignment::Member(id) if id!=self.account)
        {
            Some("No alert for this account.")
        } else if !plan.rule.has_alert_times() {
            Some("No alert times were selected.")
        } else {
            None
        };
        if let Some(message) = reason {
            lines.push(message.into());
        } else {
            let next = match next(&self.conn, key, &zone, now) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            lines.push(next);
        }
        let last = match previous(&self.conn, key, now) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if let Some(last) = last {
            lines.push(last);
        }
        if let Some(id) = detail.revision {
            let updated = match source(&self.conn, key.archive, id, "Schedule", &zone) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            lines.push(updated);
        }
        if let Some(id) = detail.alert_version {
            let updated = match source(&self.conn, key.archive, id, "Reminders", &zone) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            lines.push(updated);
        }
        match sync(&self.conn, key.archive, &zone, &mut lines) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        detail.explanation = lines;
        Ok(detail)
    }
}

/// The active deadline can differ from the nominal slot after a quiet interval or a snooze.
fn next(conn: &Connection, key: Ref, zone: &TimeZone, now: Timestamp) -> Result<String, Error> {
    let row = match conn
        .query_row(
            "SELECT deadline_slot,deadline_fire_ms,deadline_tzdb,
        EXISTS(SELECT 1 FROM delivery WHERE delivery_archive_id=?1 AND delivery_item_id=?2
        AND delivery_revision=deadline_revision AND delivery_fire_ms=deadline_fire_ms
        AND delivery_state='reserved' AND delivery_platform_id IS NOT NULL)
        FROM deadline WHERE deadline_archive_id=?1 AND deadline_item_id=?2",
            params![key.archive, key.item],
            |r| <(Vec<u8>, i64, String, bool)>::try_from(r),
        )
        .optional()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Some((body, fire, version, registered)) = row else {
        return Ok("No further local deadline is armed.".into());
    };
    let slot: Slot = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let time = match format_time(zone, fire) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let state = if registered {
        "Registered with this device"
    } else if fire <= now.as_millisecond() {
        "Due for reconciliation"
    } else {
        "Next planned alert"
    };
    let mut line = format!("{state} · {time}.");
    if fire != slot.when.as_millisecond() {
        let due = zone.to_datetime(slot.when).strftime("%b %-d %H:%M");
        line.push_str(&format!(" Scheduled for {due}."));
    }
    if slot.adjusted {
        line.push_str(" Adjusted for a clock change.");
    }
    if slot.moved {
        line.push_str(" Moved for this time only.");
    }
    if version != sillok_core::TZDB {
        line.push_str(" Time-zone data changed. Recalculation pending.");
    }
    Ok(line)
}

/// Retain the previous slot's own zone even after travel or a revision change.
fn previous(conn: &Connection, key: Ref, now: Timestamp) -> Result<Option<String>, Error> {
    let row=match conn.query_row("SELECT delivery_state,delivery_due_ms,delivery_fire_ms,delivery_attempts,delivery_revision,delivery_platform_id IS NOT NULL,delivery_platform_id IS 'review'
        FROM delivery WHERE delivery_archive_id=?1 AND delivery_item_id=?2 AND delivery_fire_ms<=?3
        ORDER BY delivery_fire_ms DESC LIMIT 1",params![key.archive,key.item,now.as_millisecond()],|r|<(String,i64,i64,u8,Uuid,bool,bool)>::try_from(r)).optional() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Some((state, due, fire, attempts, revision, submitted, review)) = row else {
        return Ok(None);
    };
    let state = match state.as_str() {
        "reserved" if submitted => "registered with the OS",
        "reserved" => "awaiting registration",
        "claimed" => "submission in progress",
        "submitted" if review => "grouped for review in Reminders",
        "submitted" => "accepted by the OS, display unconfirmed",
        "failed" if attempts >= 10 => "submission failed, retries exhausted",
        "failed" => "submission failed, retry pending",
        "cancel" => "withdrawal pending",
        "withdrawn" => "withdrawn",
        "acted" => "action recorded",
        "dismissed" => "dismissed without completion",
        _ => return Err(Domain::Reference.into()),
    };
    let event = match super::ledger::event(conn, key.archive, revision) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let sillok_core::task::Change::Schedule {
        plan: Some(plan), ..
    } = event.change
    else {
        return Err(Domain::Reference.into());
    };
    let zone = match plan.rule.validate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let due = match format_time(&zone, due) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let alarm = match format_time(&zone, fire) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(Some(format!(
        "Previous · {due}, requested {alarm} in {} · {state}.",
        plan.rule.zone
    )))
}

/// The location of the change is safe to expose. A local UUID need not be a person's public name.
fn source(
    conn: &Connection,
    archive: Uuid,
    id: Uuid,
    name: &str,
    zone: &TimeZone,
) -> Result<String, Error> {
    let (local,at)=match conn.query_row("SELECT ledger_local,ledger_recorded_ms FROM ledger WHERE ledger_archive_id=?1 AND ledger_id=?2",params![archive,id],|r|<(bool,i64)>::try_from(r)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let device = if local { "here" } else { "on another device" };
    let stamp = match format_time(zone, at) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(format!("{name} updated {device} · {stamp}."))
}

/// A server receipt never implies delivery to an offline peer.
fn sync(
    conn: &Connection,
    archive: Uuid,
    zone: &TimeZone,
    lines: &mut Vec<String>,
) -> Result<(), Error> {
    let mut query=match conn.prepare_cached("SELECT destination_kind,destination_last_ms,destination_pending FROM destination WHERE destination_archive_id=?1 ORDER BY destination_kind") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match query.query([archive]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    loop {
        let row = match rows.next() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let Some(row) = row else { break };
        let (name, ms, queued) = match <(String, Option<i64>, i64)>::try_from(row) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let label = if name == "git" { "Git" } else { "Service" };
        let last = match ms {
            Some(at) => {
                let when = match format_time(zone, at) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                format!("last receipt {when}")
            }
            None => "no receipt yet".to_owned(),
        };
        lines.push(format!(
            "{label} · {last} · {queued} queued. Offline peers may still alert."
        ));
    }
    Ok(())
}

fn format_time(zone: &TimeZone, ms: i64) -> Result<String, Error> {
    let when = match Timestamp::from_millisecond(ms) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(zone
        .to_datetime(when)
        .strftime("%b %-d, %Y at %H:%M")
        .to_string())
}
