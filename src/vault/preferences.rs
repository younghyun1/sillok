//! Remove-wins reminder settings. Every unobserved disable remains effective
//! until the user changes the setting on a device which has seen it.
use crate::error::SillokError as Error;
use rusqlite::{Connection, OptionalExtension, params};
use sillok_core::{
    Error as Domain,
    task::{Change, Event},
};
use uuid::Uuid;

const MAX_OBSERVED: usize = 256;

/// Fill causal references inside the same transaction as the local command.
/// Retries must regenerate the original references, not the latest ones.
pub(super) fn prepare(conn: &Connection, event: &mut Event) -> Result<(), Error> {
    let Change::Remind {
        base, item, seen, ..
    } = &mut event.change
    else {
        return Ok(());
    };
    if !seen.is_empty() {
        return Err(Domain::Denied.into());
    }
    let mut statement=match conn.prepare_cached("SELECT observation_parent_id FROM observation WHERE observation_archive_id=?1
        AND observation_version_id=?3 AND observation_item_id=?2
        UNION ALL SELECT lineage_version_id FROM lineage WHERE lineage_archive_id=?1 AND lineage_subject_id=?2
        AND lineage_kind='reminder' AND lineage_leaf=1 AND lineage_version_id IS NOT ?4
        AND NOT EXISTS(SELECT 1 FROM lineage WHERE lineage_archive_id=?1 AND lineage_version_id=?3)
        ORDER BY 1 LIMIT 257") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let rows = match statement.query_map(params![event.archive, *item, event.id, *base], |r| {
        r.get::<_, Uuid>(0)
    }) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    for row in rows {
        let id = match row {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if seen.len() >= MAX_OBSERVED {
            return Err(Domain::Limit.into());
        }
        seen.push(id);
    }
    Ok(())
}

/// A simultaneous edit is an additional parent. Preserve edges to versions
/// absent from this grant without assuming any authority over another object.
pub(super) fn observe(
    conn: &Connection,
    event: &Event,
    item: Uuid,
    base: Option<Uuid>,
    seen: &[Uuid],
) -> Result<(), Error> {
    if seen.is_empty() {
        return Ok(());
    }
    if seen.len() > MAX_OBSERVED
        || base.is_none()
        || !seen.windows(2).all(|pair| pair[0] < pair[1])
        || seen
            .iter()
            .any(|v| v.is_nil() || *v == event.id || Some(*v) == base)
    {
        return Err(Domain::Invalid("reminder observations").into());
    }
    let mut link = match conn.prepare_cached("INSERT INTO observation VALUES(?,?,?,?)") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    for id in seen {
        match link.execute(params![event.archive, item, event.id, id]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    match conn.execute("UPDATE lineage SET lineage_leaf=0 WHERE lineage_archive_id=?1 AND lineage_subject_id=?2
        AND lineage_kind='reminder' AND lineage_version_id IN (SELECT observation_parent_id FROM observation
            WHERE observation_archive_id=?1 AND observation_version_id=?3)",params![event.archive,item,event.id]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Select the disabled leaf first and break ties by operation ID. No clock,
/// relay order or arrival sequence participates in the decision.
pub(super) fn materialize(conn: &Connection, event: &Event, local: bool) -> Result<(), Error> {
    let Change::Remind {
        item,
        base,
        settings,
        ..
    } = &event.change
    else {
        return Err(Domain::Reference.into());
    };
    if settings.quiet.is_some_and(|h| h.start == h.end) {
        return Err(Domain::Invalid("quiet hours").into());
    }
    let archive = event.archive;
    if local {
        let prior = match conn
            .query_row(
                "SELECT preference_version FROM preference
            WHERE preference_archive_id=? AND preference_item_id=?",
                params![archive, item],
                |r| r.get::<_, Uuid>(0),
            )
            .optional()
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if prior != *base {
            return Err(Domain::Conflict.into());
        }
    }
    let selected=match conn.query_row("SELECT lineage_version_id,lineage_enabled FROM lineage
        WHERE lineage_archive_id=?1 AND lineage_subject_id=?2 AND lineage_kind='reminder' AND lineage_leaf=1
        ORDER BY lineage_enabled,lineage_version_id DESC LIMIT 1",params![archive,item],|r|<(Uuid,bool)>::try_from(r)).optional() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (winner, enabled) = match selected {
        Some(value) => value,
        None => return Err(Domain::Reference.into()),
    };
    if local && winner != event.id {
        return Err(Domain::Conflict.into());
    }
    match conn.execute("INSERT INTO preference VALUES(?1,?2,?3,?4)
        ON CONFLICT(preference_archive_id,preference_item_id) DO UPDATE SET preference_version=?3,preference_enabled=?4",
        params![archive,item,winner,enabled]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute("UPDATE ledger SET ledger_conflict=ledger_id<>?3 WHERE ledger_archive_id=?1
        AND ledger_id IN (SELECT lineage_version_id FROM lineage WHERE lineage_archive_id=?1 AND lineage_subject_id=?2
            AND lineage_kind='reminder' AND lineage_leaf=1)",params![archive,item,winner]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
