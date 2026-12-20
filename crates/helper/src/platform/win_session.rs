//! A windowless Win32 session loop for power, clock and lock changes and the tray menu.

use crate::event::{Event, Inbox};
use sillok::vault::replica::status::Service;
use std::path::PathBuf;
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, AtomicI64, Ordering},
};
use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::{
            LibraryLoader::GetModuleHandleW,
            RemoteDesktop::{NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification},
        },
        UI::{
            Shell::{
                NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
                Shell_NotifyIconW,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, PCWSTR, w},
};

static OWNER: OnceLock<Inbox> = OnceLock::new();
static STORE: OnceLock<PathBuf> = OnceLock::new();
static CONNECTION: std::sync::RwLock<Service> = std::sync::RwLock::new(Service::Local);
static MUTED: AtomicBool = AtomicBool::new(false);
static NEXT: AtomicI64 = AtomicI64::new(0);
const TRAY: u32 = WM_APP + 71;

/// Publish only scheduling metadata to the window thread.
pub fn status(wake: Option<i64>, muted: bool, service: Service) {
    if let Ok(mut value) = CONNECTION.write() {
        *value = service;
    }
    MUTED.store(muted, Ordering::Relaxed);
    let at = match wake {
        Some(at) => at,
        None => 0,
    };
    NEXT.store(at, Ordering::Relaxed);
}

/// Register exactly one message pump per helper process.
pub fn start(inbox: Inbox, path: PathBuf) {
    if OWNER.set(inbox).is_err() || STORE.set(path).is_err() {
        return;
    }
    let run = || {
        if let Err(error) = listen() {
            tracing::warn!(
                code = error.code().0,
                "Session notification registration failed"
            );
            send(Event::Fault("Session lock signals unavailable."));
        }
    };
    if std::thread::Builder::new()
        .name("session-events".into())
        .spawn(run)
        .is_err()
    {
        send(Event::Fault("Cannot start the desktop session monitor."));
    }
}

/// A native callback never waits for the vault.
fn send(message: Event) {
    if let Some(channel) = OWNER.get()
        && channel.try_send(message).is_err()
    {
        tracing::warn!("Session event queue full");
    }
}

/// A hidden top-level window receives broadcasts which message-only windows miss.
fn listen() -> windows::core::Result<()> {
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
        match WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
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
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            DispatchMessageW(&msg);
        }
        if !Shell_NotifyIconW(NIM_DELETE, &tray).as_bool() {
            tracing::debug!("Tray already removed");
        }
        DestroyWindow(window)
    }
}

/// WM_WTSSESSION_CHANGE uses numeric reason codes, never pointers supplied by other applications.
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_WTSSESSION_CHANGE if w.0 as u32 == WTS_SESSION_LOCK => {
            send(Event::Screen(crate::privacy::Source::Session, true))
        }
        WM_WTSSESSION_CHANGE if w.0 as u32 == WTS_SESSION_UNLOCK => {
            send(Event::Screen(crate::privacy::Source::Session, false))
        }
        WM_TIMECHANGE | WM_POWERBROADCAST => send(Event::Reconcile),
        TRAY if matches!(l.0 as u32, WM_RBUTTONUP | WM_LBUTTONUP) => {
            if menu(hwnd).is_err() {
                send(Event::Fault("Tray menu unavailable."));
            }
        }
        WM_ENDSESSION if w.0 != 0 => send(Event::Quit),
        // SAFETY: pass the unmodified message to the OS default procedure.
        _ => return unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
    LRESULT(0)
}

/// Menu strings are copied by Win32. Release the menu even when showing it fails.
fn menu(window: HWND) -> windows::core::Result<()> {
    let muted = MUTED.load(Ordering::Relaxed);
    let at = NEXT.load(Ordering::Relaxed);
    let label = match jiff::Timestamp::from_millisecond(at) {
        Ok(value) if at != 0 => format!(
            "Next {}",
            jiff::tz::TimeZone::system()
                .to_datetime(value)
                .strftime("%a %H:%M")
        ),
        _ => "No active reminders".into(),
    };
    // SAFETY: the popup and its window are used only on the creating thread.
    unsafe {
        let popup = match CreatePopupMenu() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let result = populate(popup, &HSTRING::from(label), muted);
        if result.is_ok() {
            let mut point = POINT::default();
            if GetCursorPos(&mut point).is_ok() {
                if !SetForegroundWindow(window).as_bool() {
                    tracing::debug!("Tray focus unavailable");
                }
                match TrackPopupMenu(
                    popup,
                    TPM_RETURNCMD | TPM_RIGHTBUTTON,
                    point.x,
                    point.y,
                    None,
                    window,
                    None,
                )
                .0
                {
                    1 => send(Event::Mute),
                    2 => send(Event::Quit),
                    3 => open(),
                    _ => {}
                }
            }
        }
        match DestroyMenu(popup) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        result
    }
}

/// Only explicit menu choices can lock or mute a profile.
fn populate(popup: HMENU, label: &HSTRING, muted: bool) -> windows::core::Result<()> {
    // SAFETY: caller owns the live menu, and AppendMenuW copies each NUL-terminated string.
    unsafe {
        match AppendMenuW(popup, MF_STRING | MF_DISABLED, 0, label) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let service = match CONNECTION.read() {
            Ok(state) => state.title(),
            Err(_) => "Sync unavailable",
        };
        match AppendMenuW(popup, MF_STRING | MF_DISABLED, 0, &HSTRING::from(service)) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match AppendMenuW(popup, MF_STRING, 3, w!("Open Today")) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match AppendMenuW(
            popup,
            MF_STRING,
            1,
            if muted {
                w!("Resume reminders")
            } else {
                w!("Mute here")
            },
        ) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        AppendMenuW(
            popup,
            MF_STRING,
            2,
            w!("Lock vault and quit helper (stops reminders)"),
        )
    }
}

/// The argument list goes directly to a known sibling executable.
fn open() {
    let Some(path) = STORE.get() else {
        return;
    };
    let exe = match std::env::current_exe() {
        Ok(value) => value,
        Err(_) => return send(Event::Fault("Cannot locate desktop application.")),
    };
    if std::process::Command::new(exe.with_file_name("sillok-desktop.exe"))
        .arg("--store")
        .arg(path)
        .spawn()
        .is_err()
    {
        send(Event::Fault("Cannot open Today."));
    }
}
