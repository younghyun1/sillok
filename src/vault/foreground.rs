//! Foreground-only reminders for a visible unlocked tab. No browser timers survive locking.
use super::{ledger, profile::Vault};
use crate::error::SillokError as Error;
use jiff::Timestamp;
use serde::Serialize;
use sillok_core::{Error as Domain, schedule::clock::millis, task::Change};
use uuid::Uuid;

/// Expiring action handle. Sensitive titles stay inside the worker.
#[derive(Serialize)]
pub struct Prompt {
    pub handle: Uuid,
    pub title: Option<String>,
    pub fire: i64,
}

/// Re-read on visibility, data changes and the next absolute deadline only.
#[derive(Serialize)]
pub struct Active {
    pub wake: Option<i64>,
    pub alerts: Vec<Prompt>,
}

impl Vault {
    /// Use the same lease and click logic as native delivery. Yield after a bounded catch-up.
    pub fn foreground(&mut self, now: Timestamp) -> Result<Active, Error> {
        let ms = millis(now);
        let mut wake = match self.wake_at() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        for _ in 0..8 {
            if !wake.is_some_and(|when| when <= ms) {
                break;
            }
            let claim = match self.claim(now) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if let Some(alert) = claim {
                match self.submitted(alert.handle, Some("tab"), now) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
            }
            let next = match self.wake_at() {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            wake = next;
        }
        match self.conn.execute("UPDATE delivery SET delivery_state='withdrawn',delivery_platform_id=NULL
            WHERE delivery_state='cancel' AND (delivery_platform_id IS NULL OR delivery_platform_id='tab')",[]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let mut stmt = match self.conn.prepare_cached("SELECT delivery_handle,delivery_fire_ms,item_title,ledger_body FROM delivery
            JOIN archive ON archive_id=delivery_archive_id
            JOIN member ON member_archive_id=archive_id AND member_epoch=archive_epoch AND member_account_id=?1
            JOIN item ON item_archive_id=archive_id AND item_id=delivery_item_id
            JOIN preference ON preference_archive_id=archive_id AND preference_item_id=item_id AND preference_enabled=1
            JOIN ledger ON ledger_archive_id=archive_id AND ledger_id=preference_version
            JOIN schedule ON schedule_archive_id=archive_id AND schedule_revision=delivery_revision AND schedule_active=1
            WHERE delivery_state='submitted' AND delivery_platform_id='tab' AND delivery_fire_ms<=?2 AND delivery_expires_ms>?2
            AND member_role<>'viewer' AND item_reason IS NULL AND item_status<>'completed' AND (schedule_assignee IS NULL OR schedule_assignee=?1)
            AND NOT EXISTS(SELECT 1 FROM muted WHERE muted_archive_id=archive_id AND muted_item_id=item_id)
            ORDER BY delivery_fire_ms,delivery_handle LIMIT 4") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let rows = match stmt.query_map(rusqlite::params![self.account, ms], |row| {
            <(Uuid, i64, String, Vec<u8>)>::try_from(row)
        }) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut alerts = Vec::new();
        for row in rows {
            let (handle, fire, title, bytes) = match row {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let event = match ledger::decode(&bytes) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let sensitive = match event.change {
                Change::Remind { settings, .. } => settings.sensitive,
                _ => return Err(Domain::Reference.into()),
            };
            alerts.push(Prompt {
                handle,
                title: (!sensitive).then_some(title),
                fire,
            });
        }
        Ok(Active { wake, alerts })
    }
}
