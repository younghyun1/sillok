//! macOS schedules up to 48 one-shot alerts. A timer advances the horizon without double delivery.
use super::{Error, Owner, Platform, Timestamp};
use std::collections::HashMap;
use uuid::Uuid;

/// Entries are discarded as soon as they leave the bounded OS horizon.
#[derive(Default)]
pub(super) struct Requests {
    sent: HashMap<Uuid, Option<i64>>,
    retry: Option<i64>,
    pub(super) dirty: bool,
}

impl Requests {
    /// If the OS has yet to acknowledge an overdue request, avoid spinning on a past deadline.
    pub(super) fn deadline(&self, next: Option<i64>) -> Option<i64> {
        let now = Timestamp::now().as_millisecond();
        let retry = self
            .sent
            .values()
            .filter_map(|v| *v)
            .chain(self.retry)
            .min();
        if self.retry.is_some() && next.is_some_and(|ms| ms <= now) {
            return retry;
        }
        let at = next.map(|deadline| {
            if deadline <= now {
                now.saturating_add(30_000)
            } else {
                deadline
            }
        });
        at.into_iter().chain(retry).min()
    }
}

impl Owner {
    /// A bridge restart or unmute asks the OS to replace each pending request by the same ID.
    pub(super) fn reset_requests(&mut self) {
        self.requests = Requests {
            dirty: true,
            ..Requests::default()
        };
        self.pending.clear();
    }

    /// Refill from durable state. No bridge receives archive keys, rule bodies or titles.
    pub(super) fn reserve(&mut self) -> Result<(), Error> {
        let now = Timestamp::now();
        let ms = now.as_millisecond();
        let horizon = match self.vault.horizon(now, 48) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let entries = &mut self.requests;
        entries.dirty = false;
        entries.sent.retain(|key, timeout| {
            timeout.is_none_or(|end| end > ms)
                && horizon.upcoming.iter().any(|alert| alert.handle == *key)
        });
        if entries.retry.is_some_and(|next| next > ms) {
            return Ok(());
        }
        entries.retry = None;
        for alert in horizon.upcoming {
            if entries.sent.contains_key(&alert.handle) {
                continue;
            }
            if self.out.platform.try_send(Platform::Send(alert)).is_err() {
                entries.retry = Some(ms.saturating_add(5_000));
                break;
            }
            entries
                .sent
                .insert(alert.handle, Some(ms.saturating_add(30_000)));
        }
        Ok(())
    }

    /// A late OS reply can never resurrect an expired or remotely cancelled request.
    pub(super) fn reserved(&mut self, handle: Uuid, accepted: bool) -> Result<(), Error> {
        if let Some(confirmation) = self.requests.sent.get_mut(&handle) {
            if accepted {
                match self.vault.scheduled(&[handle], &[]) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                *confirmation = None;
                return Ok(());
            }
            self.requests.sent.remove(&handle);
            self.requests.retry = Some(Timestamp::now().as_millisecond().saturating_add(300_000));
            self.issue("macOS declined a reminder. Check notification settings.");
        }
        Ok(())
    }
}
