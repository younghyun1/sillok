//! Native result handling and subscription invalidation.
#[cfg(not(target_os = "macos"))]
use super::Platform;
use super::{Error, Event, Owner, Reply, Timestamp};
impl Owner {
    /// Resume encrypted submissions after the final screen lock clears.
    fn drain_inbox(&mut self) {
        if let Err(error) = self.vault.drain_inbox() {
            tracing::warn!(code = error.code(), "Inbox replay incomplete");
            self.issue("Some queued submissions could not be processed. Unlock again to retry.");
        }
        self.out.sync.dirty(true);
    }
    /// Process adapter acknowledgements only in the originating vault.
    pub(super) fn native(&mut self, event: Event) -> Result<(), Error> {
        let now = Timestamp::now();
        match event {
            #[cfg(target_os = "macos")]
            Event::Bridge => self.reset_requests(),
            #[cfg(not(target_os = "macos"))]
            Event::Wake if !self.muted => {
                let due = match self.vault.claim_desktop(now) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                if let Some(mut alert) = due {
                    if self.screens.hidden() {
                        alert.title = None;
                    }
                    let handle = alert.handle;
                    if self.out.platform.try_send(Platform::Send(alert)).is_ok() {
                        return Ok(());
                    }
                    match self.vault.submitted(handle, None, now) {
                        Ok(_) => {}
                        Err(error) => return Err(error),
                    }
                }
            }
            Event::Reconcile => return self.rearm(),
            #[cfg(target_os = "macos")]
            Event::Submitted { handle, platform } => {
                return self.reserved(handle, platform.is_some());
            }
            #[cfg(not(target_os = "macos"))]
            Event::Submitted { handle, platform } => {
                let valid = match self.vault.submitted(handle, platform.as_deref(), now) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                if valid && platform.is_some() {
                    self.notify();
                }
                if platform.is_none() {
                    self.issue(
                        "The notification service declined a request. A retry is scheduled.",
                    );
                }
                if !valid && platform.is_some() {
                    let cancel = sillok::vault::delivery::Cancellation { handle, platform };
                    if self
                        .out
                        .platform
                        .try_send(Platform::Cancel(cancel))
                        .is_err()
                    {
                        self.issue("Could not remove a stale banner.");
                    }
                }
            }
            Event::Withdrawn(handle) => {
                self.pending.remove(&handle);
                match self.vault.withdrawn(handle) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
            }
            #[cfg(unix)]
            Event::Action(handle, click) => match self.vault.click(handle, click, now) {
                Ok(_) => self.notify(),
                Err(error) => return Err(error),
            },
            Event::Screen(source, locked) => {
                if self.screens.update(source, locked) {
                    #[cfg(target_os = "macos")]
                    {
                        self.requests.dirty = true;
                    }
                    if !self.screens.hidden() {
                        self.drain_inbox();
                    }
                    self.visibility_changed();
                }
            }
            Event::Mute => return self.toggle(),
            Event::Fault(message) => self.issue(message),
            Event::Wake | Event::Local(..) | Event::Sync(_) | Event::Lock | Event::Quit => {}
        }
        Ok(())
    }

    /// Device-wide mute lasts until explicitly resumed or the session ends.
    pub(super) fn toggle(&mut self) -> Result<(), Error> {
        if self.muted {
            match self.rearm() {
                Ok(()) => {}
                Err(error) => return Err(error),
            }
            #[cfg(target_os = "macos")]
            self.reset_requests();
            self.muted = false;
            self.arm(None);
            Ok(())
        } else {
            match self.vault.cancel_all() {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            self.muted = true;
            self.arm(None);
            Ok(())
        }
    }

    /// A fresh generation signals subscribers, who reload only their active view.
    pub(super) fn notify(&mut self) {
        // While hidden, only OS unlock subscribers remain. Sync must not wake them.
        if !self.screens.hidden() {
            self.visibility_changed();
        }
    }

    pub(super) fn visibility_changed(&mut self) {
        for stream in self.waiters.drain(..) {
            let result = if self.screens.hidden() {
                Reply::result(Err(Error::operation(
                    "screen_locked",
                    "Unlock your desktop to continue.",
                )))
            } else {
                Reply::Changed(self.generation)
            };
            if self.out.replies.try_send((stream, result)).is_err() {
                tracing::debug!("Waiter disconnected");
            }
        }
    }
}
