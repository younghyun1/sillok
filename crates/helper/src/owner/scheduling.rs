//! The next timer, the notification menu and OS cancellations follow a committed change.
use super::{Deadline, Error, Owner, Platform};

impl Owner {
    /// Time changes coalesce through one watch channel. No proportional in-memory timer heap.
    pub(super) fn arm(&mut self, at: Option<i64>) {
        self.armed = Deadline {
            at,
            serial: self.armed.serial.wrapping_add(1),
        };
        // Never present session expiry as the next reminder in the tray.
        let expiry = self.vault.session().deadline_ms();
        self.out.timer.send_replace(Deadline {
            at: Some(match at {
                Some(wake) => wake.min(expiry),
                None => expiry,
            }),
            ..self.armed
        });
        self.platform_status();
    }

    /// Publish the last observed online state without changing any timer.
    fn platform_status(&self) {
        if self
            .out
            .platform
            .try_send(Platform::State {
                wake: self.armed.at,
                muted: self.muted,
                service: self.service,
            })
            .is_err()
        {
            tracing::debug!("Platform status queue full");
        }
    }

    /// Durable local work always precedes notifications and external submission.
    pub(super) fn flush(&mut self, reset: bool) -> Result<(), Error> {
        let generation = match self.vault.generation() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let previous = self.service;
        if generation != self.generation || reset {
            self.service = match self.vault.service() {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
        }
        #[cfg(target_os = "macos")]
        if !self.muted && (reset || generation != self.generation || self.requests.dirty) {
            match self.reserve() {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        if generation != self.generation {
            self.generation = generation;
            self.notify();
        }
        let entries = match self.vault.cancellations() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        for entry in entries {
            let handle = entry.handle;
            if self.pending.contains(&handle) {
                continue;
            }
            if self.out.platform.try_send(Platform::Cancel(entry)).is_err() {
                break;
            }
            self.pending.insert(handle);
        }
        let wake = if self.muted {
            None
        } else {
            match self.vault.wake_at() {
                Ok(value) => value,
                Err(error) => return Err(error),
            }
        };
        #[cfg(target_os = "macos")]
        let wake = if self.muted {
            None
        } else {
            self.requests.deadline(wake)
        };
        if reset || wake != self.armed.at {
            self.arm(wake);
        } else if previous != self.service {
            self.platform_status();
        }
        Ok(())
    }
}
