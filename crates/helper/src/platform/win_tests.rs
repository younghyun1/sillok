//! Windows session events for a disposable desktop and synthetic store.
use super::{
    win_privacy::{flags, observe},
    win_pump::TEST_WINDOW,
};
use crate::{event::Event, privacy::Source};
use std::{sync::atomic::Ordering, time::Duration};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    System::RemoteDesktop::{
        WTS_SESSIONSTATE_LOCK, WTS_SESSIONSTATE_UNKNOWN, WTS_SESSIONSTATE_UNLOCK, WTSINFOEXW,
    },
    UI::WindowsAndMessaging::{
        PostMessageW, WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
    },
};

#[test]
fn incomplete_or_unknown_session_details_dont_imply_an_unlock() {
    let size = size_of::<WTSINFOEXW>() as u32;
    let mut details = WTSINFOEXW::default();
    // SAFETY: the test controls the entire WTS allocation and passes no more than its length.
    unsafe {
        assert_eq!(flags(&details, size), None);
        details.Level = 1;
        for (value, expected) in [
            (WTS_SESSIONSTATE_LOCK, Some(true)),
            (WTS_SESSIONSTATE_UNLOCK, Some(false)),
            (WTS_SESSIONSTATE_UNKNOWN, None),
        ] {
            details.Data.WTSInfoExLevel1.SessionFlags = value as i32;
            assert_eq!(flags(&details, size - 1), None);
            assert_eq!(flags(&details, size), expected);
        }
    }
}

/// Never send a synthetic message to a window discovered by title or class.
fn signal(message: u32) -> windows::core::Result<()> {
    let own = TEST_WINDOW.load(Ordering::Acquire);
    if own.is_null() {
        return Err(windows::core::Error::from_thread());
    }
    // SAFETY: tests run with this process's own registered pump and no pointers in the payload.
    unsafe {
        PostMessageW(
            Some(HWND(own)),
            WM_WTSSESSION_CHANGE,
            WPARAM(message as usize),
            LPARAM(0),
        )
    }
}

/// Exercise real Win32 dispatch with the storage owner initially busy.
#[tokio::test(flavor = "current_thread")]
#[ignore = "requires a dedicated, unlocked Windows desktop or isolated Wine prefix"]
async fn native_lock_survives_full_inbox() -> Result<(), Box<dyn std::error::Error>> {
    let (inbox, receive) = crossbeam_channel::bounded(1);
    let (screens, pump) = match observe(&inbox, std::path::Path::new("unused-test-profile")).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(!screens.hidden());
    tokio::time::sleep(Duration::from_millis(50)).await;
    while let Ok(event) = receive.try_recv() {
        assert!(matches!(event, Event::Fault(_)));
    }
    assert!(inbox.try_send(Event::Wake).is_ok());
    for (message, expected) in [(WTS_SESSION_LOCK, true), (WTS_SESSION_UNLOCK, false)] {
        match signal(message) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        if expected {
            let limit = tokio::time::Instant::now() + Duration::from_secs(3);
            while super::win_privacy::last_observation() != Some(true) {
                if tokio::time::Instant::now() >= limit {
                    return Err(std::io::Error::other("The window did not receive the lock").into());
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            tokio::task::yield_now().await;
            assert!(matches!(receive.try_recv(), Ok(Event::Wake)));
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        loop {
            if let Ok(Event::Screen(Source::Session, locked)) = receive.try_recv() {
                assert_eq!(locked, expected);
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(std::io::Error::other("Windows session change lost").into());
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
    drop(pump);
    Ok(())
}
