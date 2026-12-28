//! Durable notification leases. No platform calls inside SQLite transactions.

use super::{briefing, claims, deadlines, profile::Vault};
use crate::error::SillokError as Error;
use jiff::Timestamp;
use rusqlite::{TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use sillok_core::{client::Ref, schedule::clock::millis};
use uuid::Uuid;

/// The preview is local to native delivery. Never serialize it with the callback handle.
#[derive(Clone, Serialize, Deserialize)]
pub struct Alert {
    pub handle: Uuid,
    pub fire: i64,
    pub strong: bool,
    pub sensitive: bool,
    #[serde(skip)]
    pub title: Option<std::sync::Arc<str>>,
    /// Presentation-only catch-up notice. Never expose action buttons for this handle.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub review: bool,
}

/// Only public, single-line task titles may leave the vault. Bound the native bridge payload.
pub(super) fn preview(title: &str, sensitive: bool) -> Option<std::sync::Arc<str>> {
    if sensitive {
        return None;
    }
    let mut text = String::with_capacity(title.len().min(160));
    for (index, ch) in title.trim().chars().enumerate() {
        if index == 160 {
            text.push('…');
            break;
        }
        match ch {
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{fffe}' | '\u{ffff}' => {}
            c if c.is_control() || c.is_whitespace() => text.push(' '),
            c => text.push(c),
        }
    }
    let text = text.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.into())
    }
}

/// The platform ID is a local replacement handle. It is never sent to the sync service.
#[derive(Debug, Serialize, Deserialize)]
pub struct Cancellation {
    pub handle: Uuid,
    pub platform: Option<String>,
}

#[derive(Debug, Copy, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Click {
    Done,
    Snooze,
    Skip,
    Dismiss,
}

impl Vault {
    /// The runtime waits on the earliest armed request, retry or stale submission.
    pub fn wake_at(&self) -> Result<Option<i64>, Error> {
        let next=match self.conn.query_row("SELECT min(t) FROM (
           SELECT min(deadline_fire_ms) t FROM deadline UNION ALL
           SELECT min(briefing_lease_ms) FROM briefing WHERE briefing_cancel=0 AND briefing_attempts<10 UNION ALL
           SELECT min(delivery_lease_ms) FROM delivery WHERE delivery_state IN ('claimed','failed') AND delivery_attempts<10 UNION ALL
           SELECT min(delivery_expires_ms) FROM delivery WHERE delivery_state IN ('submitted','claimed','failed'))",[],|r|r.get(0)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(next)
    }

    /// Claim at most one alert before returning control to the event loop.
    pub fn claim(&mut self, now: Timestamp) -> Result<Option<Alert>, Error> {
        self.next_alert(now, false)
    }

    /// Desktop adapters can collapse a backlog while keeping the individual actions in the app.
    pub fn claim_desktop(&mut self, now: Timestamp) -> Result<Option<Alert>, Error> {
        self.next_alert(now, true)
    }

    /// Advance one deadline at a time to yield to IPC and revocation messages.
    fn next_alert(&mut self, now: Timestamp, desktop: bool) -> Result<Option<Alert>, Error> {
        let tx = match self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let ms = millis(now);
        match tx.execute("UPDATE delivery SET delivery_state='cancel' WHERE delivery_expires_ms<=?1 AND delivery_state IN ('submitted','claimed','failed')",[ms]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match tx.execute("DELETE FROM delivery WHERE delivery_handle IN (SELECT delivery_handle FROM delivery WHERE delivery_expires_ms<?1
            AND delivery_state IN ('acted','dismissed','withdrawn') ORDER BY delivery_expires_ms LIMIT 256)",[ms-7*86_400_000]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let due = match claims::due(&tx, self.account, now) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let alert = match due {
            Some(alert) => Some(alert),
            None => match claims::retry(&tx, self.account, ms) {
                Ok(value) => value,
                Err(error) => return Err(error),
            },
        };
        let alert = match alert {
            Some(value) if desktop => match briefing::group(&tx, value, ms) {
                Ok(value) => value,
                Err(error) => return Err(error),
            },
            None if desktop => match briefing::retry(&tx, ms) {
                Ok(value) => value,
                Err(error) => return Err(error),
            },
            value => value,
        };
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(alert)
    }

    /// Commit the system's acceptance or a bounded retry. Never treat acceptance as a user action.
    pub fn submitted(
        &mut self,
        handle: Uuid,
        platform: Option<&str>,
        now: Timestamp,
    ) -> Result<bool, Error> {
        if platform.is_some_and(|value| value.len() > 256 || value.contains('\0')) {
            return Err(sillok_core::Error::Limit.into());
        }
        let changed=match platform{
            Some(id)=>self.conn.execute("UPDATE delivery SET delivery_state='submitted',delivery_lease_ms=NULL,delivery_platform_id=?2
                WHERE delivery_handle=?1 AND delivery_state='claimed' AND delivery_expires_ms>?3",params![handle,id,millis(now)]),
            None=>self.conn.execute("UPDATE delivery SET delivery_state='failed',delivery_lease_ms=?2+min(900000,1000*(1<<delivery_attempts))
                WHERE delivery_handle=?1 AND delivery_state='claimed'",params![handle,millis(now)])
        };
        let count = match changed {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if count == 1 {
            return Ok(true);
        }
        briefing::submitted(&self.conn, handle, platform, millis(now))
    }

    /// Persist the withdrawal intent before dropping any keys or stopping the process.
    pub fn cancel_all(&mut self) -> Result<(), Error> {
        match self.conn.execute("UPDATE delivery SET delivery_state='cancel' WHERE delivery_state IN ('reserved','claimed','submitted','failed')",[]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    /// Limit the platform queue even after a long offline period.
    pub fn cancellations(&self) -> Result<Vec<Cancellation>, Error> {
        let mut stmt=match self.conn.prepare_cached("SELECT briefing_id,briefing_platform_id FROM briefing WHERE briefing_cancel=1
        UNION ALL SELECT retired_alert_handle,retired_alert_platform FROM retired_alert
        UNION ALL SELECT delivery_handle,delivery_platform_id FROM delivery WHERE delivery_state='cancel' LIMIT 64") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut rows = match stmt.query([]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut result = Vec::new();
        loop {
            let next = match rows.next() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let row = match next {
                Some(value) => value,
                None => return Ok(result),
            };
            let handle = match row.get(0) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let platform = match row.get(1) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            result.push(Cancellation { handle, platform });
        }
    }

    /// A crashed platform bridge can repeat this acknowledgement safely.
    pub fn withdrawn(&mut self, handle: Uuid) -> Result<(), Error> {
        match self.conn.execute("UPDATE delivery SET delivery_state='withdrawn',delivery_platform_id=NULL WHERE delivery_handle=?1 AND delivery_state='cancel'",[handle]) {
            Ok(0) => {
                match self.conn.execute("DELETE FROM retired_alert WHERE retired_alert_handle=?1",[handle]) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                match self.conn.execute("DELETE FROM briefing WHERE briefing_id=?1 AND briefing_cancel=1",[handle]) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
            }
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    /// Recompute a bounded chunk after a time jump or tzdb update. Return a keyset cursor.
    pub fn rearm(&mut self, after: Option<Ref>, now: Timestamp) -> Result<Option<Ref>, Error> {
        let tx = match self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut keys = Vec::with_capacity(32);
        {
            let mut stmt=match tx.prepare_cached("SELECT preference_archive_id,preference_item_id FROM preference
                WHERE preference_enabled=1 AND (?1 IS NULL OR (preference_archive_id,preference_item_id)>(?1,?2))
                ORDER BY preference_archive_id,preference_item_id LIMIT 32") {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let mut rows =
                match stmt.query(params![after.map(|k| k.archive), after.map(|k| k.item)]) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
            loop {
                let next = match rows.next() {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                let row = match next {
                    Some(value) => value,
                    None => break,
                };
                let archive = match row.get(0) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                let item = match row.get(1) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                keys.push(Ref { archive, item });
            }
        }
        for key in &keys {
            match deadlines::refresh(&tx, *key, self.account, now, false) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        if keys.len() == 32 {
            Ok(keys.last().copied())
        } else {
            Ok(None)
        }
    }
}
