//! Opt-in travel suggestions. An accepted change creates a new signed, prospective schedule revision.
use super::{ledger, profile::Vault};
use crate::error::SillokError as Error;
use jiff::{Timestamp, tz::TimeZone};
use rusqlite::{Connection, params};
use sillok_core::{
    Error as Domain,
    client::{Mutation, Pane, Query, Ref, Relocate, Travel},
    schedule::{
        calendar,
        clock::{millis, resolve},
        expand::Window,
        rule::Cadence,
        slot::Slot,
    },
    task::{Change, Plan},
};
use uuid::Uuid;

/// The projection contains only rules with civil deadlines. Fixed elapsed intervals keep their anchors.
pub(super) fn index(conn: &Connection, key: Ref, plan: Option<&Plan>) -> Result<(), Error> {
    let follow = plan.and_then(|value| match value.rule.cadence {
        Cadence::After { .. } | Cadence::Interval { .. } => None,
        _ => value.follow_device,
    });
    if let Some(device) = follow {
        match conn.execute(
            "INSERT INTO travel VALUES(?1,?2,?3,NULL) ON CONFLICT(travel_archive_id,travel_item_id)
            DO UPDATE SET travel_device_id=?3,travel_keep=NULL",
            params![key.archive, key.item, device],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    } else {
        match conn.execute(
            "DELETE FROM travel WHERE travel_archive_id=?1 AND travel_item_id=?2",
            params![key.archive, key.item],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

impl Vault {
    /// Surface one preview on the first page of Today, with no writes until the user decides.
    pub(super) fn suggestion(
        &self,
        query: &Query,
        now: Timestamp,
    ) -> Result<Option<Travel>, Error> {
        if query.pane != Pane::Today
            || query.after.is_some()
            || query.number.is_some_and(|number| number > 1)
            || query.only.is_some()
            || !query.text.is_empty()
        {
            return Ok(None);
        }
        let zone = match TimeZone::get(&query.zone) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if zone.to_datetime(now).date() != query.date {
            return Ok(None);
        }
        let value = match self.propose(&query.zone, now, query.archive, None) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(value.map(|(preview, _)| preview))
    }

    /// Verify designation, access, version and next occurrence again immediately before publication.
    pub fn travel(&mut self, request: Relocate, apply: bool, now: Timestamp) -> Result<i64, Error> {
        let key = request.key;
        let current = match self.propose(&request.zone, now, Some(key.archive), Some(key.item)) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Some((preview, plan)) = current else {
            return Err(Domain::Conflict.into());
        };
        if preview.request != request {
            return Err(Domain::Conflict.into());
        }
        if !apply {
            let tx = match self.conn.transaction() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            match tx.execute(
                "UPDATE travel SET travel_keep=?3 WHERE travel_archive_id=?1 AND travel_item_id=?2",
                params![key.archive, key.item, request.zone],
            ) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            match tx.execute(
                "UPDATE profile SET profile_generation=profile_generation+1",
                [],
            ) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            match tx.commit() {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            return self.generation();
        }
        let change = Change::Schedule {
            item: key.item,
            base: Some(request.revision),
            plan: Some(plan),
        };
        self.commit(
            key.archive,
            vec![Mutation {
                id: Uuid::now_v7(),
                change,
            }],
            now,
        )
    }

    /// Use the local follow index. No other schedule bodies or previous actions need to be hydrated.
    fn propose(
        &self,
        destination: &str,
        now: Timestamp,
        archive: Option<Uuid>,
        item: Option<Uuid>,
    ) -> Result<Option<(Travel, Box<Plan>)>, Error> {
        if destination.len() > 128 {
            return Err(Domain::Limit.into());
        }
        let zone = match TimeZone::get(destination) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if zone.iana_name().is_none() {
            return Err(Domain::Invalid("named time zone").into());
        }
        let mut query=match self.conn.prepare_cached("SELECT travel_archive_id,travel_item_id,substr(item_title,1,80),ledger_body
            FROM travel JOIN item ON item_archive_id=travel_archive_id AND item_id=travel_item_id
            JOIN schedule ON schedule_archive_id=item_archive_id AND schedule_item_id=item_id AND schedule_current=1
            JOIN ledger ON ledger_archive_id=item_archive_id AND ledger_id=schedule_revision
            JOIN archive ON archive_id=item_archive_id JOIN member ON member_archive_id=archive_id AND member_epoch=archive_epoch
            WHERE travel_device_id=?1 AND member_account_id=?2 AND member_role IN ('owner','editor')
            AND (?3 IS NULL OR archive_id=?3) AND (?4 IS NULL OR item_id=?4) AND schedule_zone<>?5 AND travel_keep IS NOT ?5
            AND archive_kind<>'shared' AND item_reason IS NULL AND item_status<>'completed' AND schedule_enabled=1
            ORDER BY travel_archive_id,travel_item_id LIMIT 32") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut rows = match query.query(params![
            self.device.id,
            self.account,
            archive,
            item,
            destination
        ]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        loop {
            let row = match rows.next() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let Some(row) = row else { return Ok(None) };
            let (archive, item, title, body) = match <(Uuid, Uuid, String, Vec<u8>)>::try_from(row)
            {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let event = match ledger::decode(&body) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let Change::Schedule {
                plan: Some(mut plan),
                ..
            } = event.change
            else {
                return Err(Domain::Reference.into());
            };
            if plan.follow_device != Some(self.device.id) {
                return Err(Domain::Denied.into());
            }
            let shifted = match adjust(&mut plan, destination, &zone, now) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let Some((previous, before, after)) = shifted else {
                continue;
            };
            let request = Relocate {
                key: Ref { archive, item },
                revision: event.id,
                zone: destination.into(),
                next_ms: millis(after.when),
            };
            return Ok(Some((
                Travel {
                    request,
                    title,
                    previous,
                    previous_ms: Some(millis(before.when)),
                },
                plan,
            )));
        }
    }
}

/// Preserve a partly completed goal until its old period ends. Flying west cannot repeat a past wall slot.
fn adjust(
    plan: &mut Plan,
    destination: &str,
    zone: &TimeZone,
    now: Timestamp,
) -> Result<Option<(String, Slot, Slot)>, Error> {
    let mut from = plan.from.max(now);
    let original = match plan.rule.validate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if let Cadence::Goal { period, .. } = plan.rule.cadence {
        let (_, end) =
            match calendar::period_bounds(original.to_datetime(now).date(), period, &original) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
        from = from.max(end);
    }
    let old = match first(plan, from) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Some(before) = old else { return Ok(None) };
    let (local, _) = match resolve(zone, before.wall) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    // End the old revision at the boundary. Extending it to the next local slot on
    // a westbound trip would let both versions issue a reminder for the same day.
    plan.from = from;
    plan.rule.resume = Some(local.max(from));
    let previous = std::mem::replace(&mut plan.rule.zone, destination.into());
    let new = match first(plan, plan.from) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(new.map(|after| (previous, before, after)))
}

/// Skip paused and explicitly omitted slots using the normal bounded expansion cursor.
fn first(plan: &Plan, from: Timestamp) -> Result<Option<Slot>, Error> {
    let mut stream = match plan.rule.expand(Window {
        from,
        until: Timestamp::MAX,
        anchor: None,
    }) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    for _ in 0..32 {
        let page = match stream.page(32) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if let Some(first) = page
            .into_iter()
            .filter(|slot| slot.eligible())
            .min_by_key(|slot| slot.when)
        {
            return Ok(Some(first));
        }
        if stream.finished() {
            return Ok(None);
        }
    }
    Ok(None)
}
