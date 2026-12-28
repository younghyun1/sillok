//! Revalidate opaque notification activations inside the same transaction as the check-in.

use super::{
    commit::{self, Session},
    delivery::Click,
    plans,
    profile::Vault,
};
use crate::error::SillokError as Error;
use jiff::Timestamp;
use rusqlite::{Connection, TransactionBehavior, params};
use sillok_core::{
    Error as Domain,
    action::{self, Action, Outcome},
    client::Ref,
    schedule::{
        clock::millis,
        slot::{Slot, SlotKey},
    },
    task::{Change, Event},
};
use uuid::Uuid;

/// A callback can reference only a previously registered local slot.
struct Activation {
    key: Ref,
    revision: Uuid,
    slot: Slot,
    next: Option<i64>,
}

impl Vault {
    /// Android receives the OS wake before it posts a notification. Check cancellation and expiry again.
    pub fn may_present(&self, handle: Uuid, now: Timestamp) -> Result<bool, Error> {
        match load(&self.conn, handle, now) {
            Ok(_) => Ok(true),
            Err(Error::Domain(Domain::Conflict)) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Android holds only a handle until wake. Resolve current access, privacy and title together.
    pub fn presentation(
        &self,
        handle: Uuid,
        now: Timestamp,
    ) -> Result<Option<super::delivery::Alert>, Error> {
        match self.may_present(handle, now) {
            Ok(true) => {}
            Ok(false) => return Ok(None),
            Err(error) => return Err(error),
        }
        match super::claims::lookup(&self.conn, handle, self.account, now.as_millisecond()) {
            Ok(alert) => Ok(Some(alert)),
            Err(Error::Domain(Domain::Conflict | Domain::Denied)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// A second click, expired alert or cancelled slot cannot produce another action.
    pub fn click(&mut self, handle: Uuid, click: Click, now: Timestamp) -> Result<i64, Error> {
        self.resolve(handle, click, now, false)
    }

    /// A button in an unlocked window must withdraw the original system notification too.
    pub(crate) fn resolve(
        &mut self,
        handle: Uuid,
        click: Click,
        now: Timestamp,
        in_app: bool,
    ) -> Result<i64, Error> {
        let tx = match self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let activation = match load(&tx, handle, now) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let key = activation.key;
        let revision = activation.revision;
        let slot = activation.slot;
        let dismissed = matches!(click, Click::Dismiss);
        let state = if in_app {
            "cancel"
        } else if dismissed {
            "dismissed"
        } else {
            "acted"
        };
        match tx.execute(
            "UPDATE delivery SET delivery_state=?2,delivery_lease_ms=NULL WHERE delivery_handle=?1",
            params![handle, state],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        if !dismissed {
            let plan = match plans::revision(&tx, key, revision, slot.when) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let member = match plan.assignment.member(self.account) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let outcome = match click {
                Click::Done => {
                    let amount = match &plan.measure {
                        Some(m) => m.amount,
                        None => 1,
                    };
                    Outcome::Done { amount }
                }
                Click::Skip => Outcome::Skip,
                Click::Snooze => {
                    let next = match activation.next {
                        Some(ms) => {
                            let value = match Timestamp::from_millisecond(ms) {
                                Ok(value) => value,
                                Err(error) => return Err(error.into()),
                            };
                            Some(value)
                        }
                        None => None,
                    };
                    let bounds = match super::snooze::bounds(&tx, &plan.rule, key, slot.when, now) {
                        Ok(value) => value,
                        Err(error) => return Err(error),
                    };
                    let limit = match next {
                        Some(next) => next.min(bounds.through),
                        None => bounds.through,
                    };
                    let until = match action::snooze(now, 10, Some(limit)) {
                        Ok(value) => value,
                        Err(error) => return Err(error.into()),
                    };
                    Outcome::Snooze { until }
                }
                Click::Dismiss => return Err(Domain::Reference.into()),
            };
            let id = Uuid::now_v7();
            let identity = SlotKey {
                archive: key.archive,
                series: key.item,
                revision,
                nominal: slot.nominal,
                member,
            };
            let action = Box::new(Action {
                id,
                key: identity,
                slot,
                actor: self.account,
                at: now,
                outcome,
                supersedes: None,
            });
            let event = Event {
                id,
                archive: key.archive,
                author: self.account,
                work: None,
                recorded: now,
                change: Change::Act { action },
            };
            match commit::apply(
                &tx,
                &event,
                Session {
                    account: self.account,
                    work: self.work,
                    now,
                    local: true,
                    epoch: None,
                },
            ) {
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
}

/// The alarm switch and mute remain authoritative even when a banner cannot be withdrawn.
fn load(conn: &Connection, handle: Uuid, now: Timestamp) -> Result<Activation, Error> {
    let mut stmt=match conn.prepare_cached("SELECT delivery_archive_id,delivery_item_id,delivery_revision,delivery_slot,
        CASE WHEN deadline_fire_ms>?2 THEN deadline_fire_ms ELSE (SELECT min(d.delivery_fire_ms) FROM delivery d
        WHERE d.delivery_archive_id=delivery.delivery_archive_id AND d.delivery_item_id=delivery.delivery_item_id
        AND d.delivery_state IN ('reserved','submitted') AND d.delivery_fire_ms>?2) END FROM delivery
        JOIN preference ON preference_archive_id=delivery_archive_id AND preference_item_id=delivery_item_id AND preference_enabled=1
        LEFT JOIN deadline ON deadline_archive_id=delivery_archive_id AND deadline_item_id=delivery_item_id
        WHERE delivery_handle=?1 AND delivery_state IN ('reserved','claimed','submitted') AND delivery_expires_ms>?2 AND delivery_fire_ms<=?2
        AND NOT EXISTS(SELECT 1 FROM delivery newer WHERE newer.delivery_archive_id=delivery.delivery_archive_id
            AND newer.delivery_item_id=delivery.delivery_item_id AND newer.delivery_fire_ms>delivery.delivery_fire_ms
            AND newer.delivery_fire_ms<=?2 AND newer.delivery_state IN ('reserved','claimed','submitted','acted','dismissed'))
        AND NOT EXISTS(SELECT 1 FROM muted WHERE muted_archive_id=delivery_archive_id AND muted_item_id=delivery_item_id)") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match stmt.query(params![handle, millis(now)]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let row = match rows.next() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let r = match row {
        Some(value) => value,
        None => return Err(Domain::Conflict.into()),
    };
    let archive = match r.get(0) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let item = match r.get(1) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let revision = match r.get(2) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let bytes: Vec<u8> = match r.get(3) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let slot = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let next = match r.get(4) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(Activation {
        key: Ref { archive, item },
        revision,
        slot,
        next,
    })
}
