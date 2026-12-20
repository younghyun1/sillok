//! Causal schedule versions, quiet hours and the independent alert switch.

use super::{deadlines, ledger};
use crate::error::SillokError as Error;
use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, params};
use sillok_core::{
    Error as Domain,
    client::Ref,
    policy::Assignment,
    schedule::{
        clock::millis,
        rule::{Cadence, Pattern},
    },
    task::{Change, Event, Plan},
};
use uuid::Uuid;

pub(crate) use deadlines::refresh;

/// Normalize frequency for indexed views. A one-off alarm remains a task.
pub(super) fn label(cadence: &Cadence) -> &'static str {
    match cadence {
        Cadence::Once => "once",
        Cadence::After { .. } => "after",
        Cadence::Goal { .. } => "goal",
        Cadence::Local { .. } => "local",
        Cadence::Interval { .. } => "interval",
        Cadence::Calendar { pattern, .. } => match pattern {
            Pattern::Daily => "daily",
            Pattern::Weekly { .. } => "weekly",
            Pattern::Monthly { .. } | Pattern::LastWeekday => "monthly",
            Pattern::Yearly { .. } => "yearly",
        },
    }
}

/// Require an extant task. A role check on the named member prevents unfulfillable assignments.
pub(crate) fn apply(
    conn: &Connection,
    event: &Event,
    session: super::commit::Session,
) -> Result<(), Error> {
    let local = session.local;
    let item = match event.change.item() {
        Some(id) => id,
        None => return Err(Domain::Reference.into()),
    };
    let archive = event.archive;
    let shared = match conn
        .query_row(
            "SELECT archive_kind='shared' FROM archive JOIN item ON item_archive_id=archive_id
        WHERE archive_id=?1 AND item_id=?2 AND item_kind='task' AND (item_reason IS NULL OR ?3=0)",
            params![archive, item, local],
            |row| row.get::<_, bool>(0),
        )
        .optional()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let shared = match shared {
        Some(value) => value,
        None => return Err(Domain::Conflict.into()),
    };
    match &event.change {
        Change::Schedule { base, plan, .. } => {
            if let Some(value) = plan {
                match value.validate(shared) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                if let Assignment::Member(actor) = value.assignment
                    && (local || session.epoch.is_some())
                {
                    match super::responsibility::assignee(conn, archive, session.epoch, actor) {
                        Ok(_) => {}
                        Err(error) => return Err(error),
                    }
                }
            }
            revise(conn, event, item, *base, plan.as_deref(), local)
        }
        Change::Remind { .. } => super::preferences::materialize(conn, event, local),
        _ => Err(Domain::Reference.into()),
    }
}

/// Keep the prior revision valid before its successor's effective boundary.
fn revise(
    conn: &Connection,
    event: &Event,
    item: Uuid,
    base: Option<Uuid>,
    plan: Option<&Plan>,
    local: bool,
) -> Result<(), Error> {
    let archive = event.archive;
    let boundary = millis(match plan {
        Some(value) => value.from,
        None => event.recorded,
    });
    let previous=match conn.query_row("SELECT schedule_revision FROM schedule WHERE schedule_archive_id=?1 AND schedule_item_id=?2 AND schedule_current=1",
        params![archive,item],|r|r.get::<_,Uuid>(0)).optional() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if let Some(parent) = base {
        let valid=match conn.query_row("SELECT EXISTS(SELECT 1 FROM schedule WHERE schedule_archive_id=?1 AND schedule_item_id=?2 AND schedule_revision=?3 AND (schedule_boundary_ms<=?4 OR ?5=0))",
            params![archive,item,parent,boundary,plan.is_some()],|r|r.get::<_,bool>(0)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if !valid {
            return Err(Domain::Conflict.into());
        }
    }
    let wins = match super::lineage::choose(conn, event, previous, local) {
        Ok(()) => true,
        Err(Error::Domain(Domain::Conflict)) if !local => false,
        Err(error) => return Err(error),
    };
    if wins {
        match conn.execute("UPDATE schedule SET schedule_current=0,schedule_active=(schedule_revision IS ?3 AND schedule_boundary_ms<?4) WHERE schedule_archive_id=?1 AND schedule_item_id=?2 AND schedule_current=1",params![archive,item,base,boundary]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match conn.execute("UPDATE schedule SET schedule_active=0 WHERE schedule_archive_id=?1 AND schedule_item_id=?2 AND schedule_boundary_ms>=?3 AND schedule_active=1",params![archive,item,boundary]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    let assignee = match plan.map(|v| v.assignment) {
        Some(Assignment::Member(value)) => Some(value),
        _ => None,
    };
    match conn.execute(
        "INSERT INTO schedule VALUES(?1,?2,?3,?4,?5,?6,?7,?7,?8,?9,?10)",
        params![
            archive,
            item,
            event.id,
            base,
            boundary,
            plan.is_some(),
            wins,
            plan.map(|p| p.rule.zone.as_str()),
            assignee,
            plan.map(|p| label(&p.rule.cadence))
        ],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    if wins {
        if previous != base {
            match super::lineage::timeline(conn, event.archive, item, event.id) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        super::travel::index(conn, Ref { archive, item }, plan)
    } else {
        Err(Domain::Conflict.into())
    }
}

/// Reconstitute the valid time interval for this schedule when applying a check-in.
pub(crate) fn revision(
    conn: &Connection,
    key: Ref,
    id: Uuid,
    when: Timestamp,
) -> Result<Box<Plan>, Error> {
    let valid=match conn.query_row("SELECT EXISTS(SELECT 1 FROM schedule WHERE schedule_archive_id=?1 AND schedule_item_id=?2
        AND schedule_revision=?3 AND schedule_active=1 AND schedule_boundary_ms<=?4 AND schedule_enabled=1 AND NOT EXISTS(
            SELECT 1 FROM schedule s WHERE s.schedule_archive_id=?1 AND s.schedule_item_id=?2 AND s.schedule_active=1
            AND s.schedule_revision<>?3 AND s.schedule_boundary_ms>=schedule.schedule_boundary_ms AND s.schedule_boundary_ms<=?4))",
        params![key.archive,key.item,id,millis(when)],|r|r.get::<_,bool>(0)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !valid {
        return Err(Domain::Conflict.into());
    }
    let event = match ledger::event(conn, key.archive, id) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match event.change {
        Change::Schedule {
            plan: Some(plan), ..
        } => Ok(plan),
        _ => Err(Domain::Reference.into()),
    }
}
