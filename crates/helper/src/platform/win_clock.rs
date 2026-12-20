//! A one-shot absolute UTC waitable timer. Cancelling its future also wakes the blocking wait.

use crate::event::Event;
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::Arc,
};
use windows::{
    Win32::{
        Foundation::{HANDLE, WAIT_OBJECT_0},
        System::Threading::{
            CreateEventW, CreateWaitableTimerExW, INFINITE, SetEvent, SetWaitableTimerEx,
            TIMER_ALL_ACCESS, WaitForMultipleObjects,
        },
    },
    core::PCWSTR,
};

/// Borrow for the duration of a single Win32 call.
fn raw(handle: &OwnedHandle) -> HANDLE {
    HANDLE(handle.as_raw_handle())
}

/// Transfer one freshly returned kernel handle into the standard RAII owner.
fn owned(result: windows::core::Result<HANDLE>) -> io::Result<OwnedHandle> {
    match result {
        // SAFETY: the successful creation call returns a new handle to be closed once.
        Ok(value) => Ok(unsafe { OwnedHandle::from_raw_handle(value.0) }),
        Err(error) => Err(io::Error::other(error)),
    }
}

struct Cancel(Arc<OwnedHandle>);
impl Drop for Cancel {
    fn drop(&mut self) {
        // SAFETY: this shared handle remains valid until both this guard and the blocking wait drop.
        if unsafe { SetEvent(raw(&self.0)) }.is_err() {
            tracing::warn!("Could not interrupt timer wait");
        }
    }
}

/// Windows uses positive 100 ns ticks since 1601 for absolute timers.
pub async fn alarm(at: i64) -> io::Result<Event> {
    let due = match at
        .checked_add(11644473600000)
        .and_then(|n| n.checked_mul(10000))
    {
        Some(n) if n > 0 => n,
        _ => return Ok(Event::Wake),
    };
    // SAFETY: unnamed, non-inheritable objects. No callback or buffer outlives this call.
    let event = unsafe { CreateEventW(None, true, false, PCWSTR::null()) };
    let event = match owned(event) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let guard = Cancel(Arc::new(event));
    let stopped = Arc::clone(&guard.0);
    // SAFETY: no name, security attributes or user pointers are supplied.
    let result = unsafe { CreateWaitableTimerExW(None, PCWSTR::null(), 0, TIMER_ALL_ACCESS.0) };
    let timer = match owned(result) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    // SAFETY: due is copied during the call. An APC and machine wake are both disabled.
    if let Err(error) = unsafe { SetWaitableTimerEx(raw(&timer), &due, 0, None, None, None, 0) } {
        return Err(io::Error::other(error));
    }
    let wait = move || {
        // SAFETY: the closure owns both handles throughout the wait.
        let ready =
            unsafe { WaitForMultipleObjects(&[raw(&timer), raw(&stopped)], false, INFINITE) };
        if ready == WAIT_OBJECT_0 {
            Ok(Event::Wake)
        } else {
            Err(io::Error::last_os_error())
        }
    };
    match tokio::task::spawn_blocking(wait).await {
        Ok(value) => value,
        Err(error) => Err(io::Error::other(error)),
    }
}
