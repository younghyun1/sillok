//! Lifetime of the Windows message queue, WTS registration and tray icon.
use super::win_session::{TRAY, procedure, send};
use crate::event::Event;
use std::{os::windows::io::AsRawHandle, thread::JoinHandle};
use windows::{
    Win32::{
        Foundation::{HANDLE, HINSTANCE, HWND, LPARAM, WAIT_OBJECT_0, WPARAM},
        System::{
            LibraryLoader::GetModuleHandleW,
            RemoteDesktop::{
                NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification,
                WTSUnRegisterSessionNotification,
            },
            Threading::{GetThreadId, WaitForSingleObject},
        },
        UI::{
            Shell::{
                NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
                Shell_NotifyIconW,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

// The isolated window test can deliver messages directly to its own HWND.
#[cfg(test)]
pub(super) static TEST_WINDOW: std::sync::atomic::AtomicPtr<core::ffi::c_void> =
    std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());

/// Held on the synchronous storage thread. Stop the native window even on an early startup error.
pub(crate) struct Pump(pub(super) JoinHandle<()>);

impl Drop for Pump {
    fn drop(&mut self) {
        if self.0.is_finished() {
            return;
        }
        let thread = HANDLE(self.0.as_raw_handle());
        // SAFETY: the JoinHandle owns this thread handle across all operations. A modal shell
        // menu can delay exit, so cleanup is best effort with a deadline on the waiting thread.
        unsafe {
            let id = GetThreadId(thread);
            if id == 0 || PostThreadMessageW(id, WM_QUIT, WPARAM(0), LPARAM(0)).is_err() {
                tracing::debug!("Session thread unavailable");
            } else if WaitForSingleObject(thread, 1000) != WAIT_OBJECT_0 {
                tracing::warn!("Session window cleanup timed out");
            }
        }
    }
}

struct Window(HWND);

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: this guard is created and dropped on the window's thread.
        if let Err(error) = unsafe { DestroyWindow(self.0) } {
            tracing::debug!(code = error.code().0, "Session window already closed");
        }
    }
}

struct Registration(HWND);

impl Drop for Registration {
    fn drop(&mut self) {
        // SAFETY: one guard for each successful WTS registration, dropped before the HWND.
        if let Err(error) = unsafe { WTSUnRegisterSessionNotification(self.0) } {
            tracing::debug!(
                code = error.code().0,
                "Session notifications already unregistered"
            );
        }
    }
}

/// A hidden top-level window receives broadcasts which message-only windows miss.
pub(super) fn listen() -> windows::core::Result<()> {
    // SAFETY: the class uses a static name and callback, and every pointer below is live for the synchronous Win32 call.
    unsafe {
        let module = match GetModuleHandleW(PCWSTR::null()) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let instance = HINSTANCE(module.0);
        let name = w!("Sillok.Session");
        let class = WNDCLASSW {
            hInstance: instance,
            lpszClassName: name,
            lpfnWndProc: Some(procedure),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_thread());
        }
        let window = match CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            name,
            name,
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        ) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let _window = Window(window);
        match WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let _registration = Registration(window);
        #[cfg(test)]
        TEST_WINDOW.store(window.0, std::sync::atomic::Ordering::Release);
        super::win_privacy::initial();
        // A low integer resource name is interpreted by LoadIconW as an ID, not a string.
        let resource = PCWSTR(std::ptr::without_provenance(1));
        let icon = match LoadIconW(Some(instance), resource) {
            Ok(icon) => icon,
            Err(_) => match LoadIconW(None, IDI_APPLICATION) {
                Ok(icon) => icon,
                Err(error) => return Err(error),
            },
        };
        let mut tray = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: window,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: TRAY,
            hIcon: icon,
            ..Default::default()
        };
        for (place, ch) in tray.szTip.iter_mut().zip("Sillok".encode_utf16()) {
            *place = ch;
        }
        if !Shell_NotifyIconW(NIM_ADD, &tray).as_bool() {
            send(Event::Fault("Notification area unavailable."));
        }
        let mut msg = MSG::default();
        let result = loop {
            match GetMessageW(&mut msg, None, 0, 0).0 {
                -1 => break Err(windows::core::Error::from_thread()),
                0 => break Ok(()),
                _ => {
                    DispatchMessageW(&msg);
                }
            }
        };
        if !Shell_NotifyIconW(NIM_DELETE, &tray).as_bool() {
            tracing::debug!("Tray already removed");
        }
        result
    }
}
