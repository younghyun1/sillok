//! Read this Windows session after WTS registration, before accepting local profile reads.
use crate::{
    event::{Event, Inbox},
    privacy::{Screens, Source},
    runtime::send,
};
use sillok::error::SillokError as Error;
use std::{path::Path, sync::OnceLock, time::Duration};
use tokio::sync::watch;
use windows::{
    Win32::System::RemoteDesktop::{
        WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK, WTS_SESSIONSTATE_UNLOCK, WTSFreeMemory,
        WTSINFOEXW, WTSQuerySessionInformationW, WTSSessionInfoEx,
    },
    core::PWSTR,
};

// One helper owns one hidden session window. The window thread never waits on the storage queue.
static STATE: OnceLock<watch::Sender<Option<bool>>> = OnceLock::new();

/// Keep only the latest OS state when a burst of callbacks outpaces the profile owner.
pub(crate) async fn observe(
    inbox: &Inbox,
    path: &Path,
) -> Result<(Screens, super::win_pump::Pump), Error> {
    let (tx, mut events) = watch::channel(None);
    if STATE.set(tx).is_err() {
        return Err(Error::operation(
            "session_busy",
            "The Windows session monitor is already running.",
        ));
    }
    let pump = match super::win_session::start(inbox.clone(), path.to_owned()) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match tokio::time::timeout(Duration::from_secs(3), events.changed()).await {
        Ok(Ok(_)) => {}
        _ => {
            return Err(Error::operation(
                "screen_state_timeout",
                "The Windows session did not answer in time. Check your session and unlock again.",
            ));
        }
    }
    let mut screens = Screens::default();
    let initial = *events.borrow_and_update();
    match initial {
        Some(active) => {
            screens.update(Source::Session, active);
        }
        None => tracing::warn!("Windows session state unavailable"),
    }
    let inbox = inbox.clone();
    tokio::spawn(async move {
        while events.changed().await.is_ok() {
            let active = *events.borrow_and_update();
            if let Some(active) = active {
                send(&inbox, Event::Screen(Source::Session, active)).await;
            }
        }
    });
    Ok((screens, pump))
}

/// Publish an observation even if a particular session provider cannot answer the query.
pub(super) fn initial() {
    if let Some(tx) = STATE.get() {
        tx.send_replace(current());
    }
}

/// On unlock, respect a newer lock observed by WTS even if a stale message was still queued.
pub(super) fn change(locked: bool) {
    if let Some(tx) = STATE.get() {
        tx.send_replace(Some(locked || current() == Some(true)));
    }
}

/// Confirm the native callback ran while the test still owns the only inbox slot.
#[cfg(test)]
pub(super) fn last_observation() -> Option<bool> {
    match STATE.get() {
        Some(tx) => *tx.borrow(),
        None => None,
    }
}

/// Only inspect the lock flags. The WTS buffer also contains personal session information.
fn current() -> Option<bool> {
    let mut data = PWSTR::null();
    let mut bytes = 0;
    // SAFETY: both outputs are local to this call. The OS allocates the buffer on success.
    if let Err(error) = unsafe {
        WTSQuerySessionInformationW(
            None,
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut data,
            &mut bytes,
        )
    } {
        tracing::debug!(code = error.code().0, "Session flags unavailable");
        return None;
    }
    if data.is_null() {
        return None;
    }
    // SAFETY: WTS returned a non-null allocation of this size. No reference escapes this
    // scope. Return the allocation to WTS exactly once, even on an unknown level or flag.
    unsafe {
        let result = flags(data.0.cast::<WTSINFOEXW>(), bytes);
        WTSFreeMemory(data.0.cast());
        result
    }
}

/// Decode only the documented level 1 lock indicator.
///
/// # Safety
/// The buffer must be readable for the reported size and initialized by WTS for this info class.
pub(super) unsafe fn flags(info: *const WTSINFOEXW, bytes: u32) -> Option<bool> {
    // SAFETY: check the length and level before reading the corresponding union member.
    unsafe {
        if bytes as usize >= size_of::<WTSINFOEXW>()
            && (&raw const (*info).Level).read_unaligned() == 1
        {
            let flags = (&raw const (*info).Data.WTSInfoExLevel1.SessionFlags).read_unaligned();
            return match flags as u32 {
                WTS_SESSIONSTATE_LOCK => Some(true),
                WTS_SESSIONSTATE_UNLOCK => Some(false),
                _ => None,
            };
        }
    }
    None
}
