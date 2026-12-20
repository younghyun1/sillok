//! Linux status notifier item. It does not need GTK, a renderer or a persistent application window.

use crate::event::{Event, Inbox};
use ksni::{MenuItem, Tray, TrayMethods, menu::StandardItem};
use std::path::PathBuf;

pub struct Menu {
    pub inbox: Inbox,
    pub path: PathBuf,
    pub muted: bool,
    pub service: sillok::vault::replica::status::Service,
    pub wake: Option<i64>,
}

impl Menu {
    /// Launch a known sibling without passing private content to a shell.
    pub(super) fn open(&self) {
        let current = match std::env::current_exe() {
            Ok(value) => value,
            Err(_) => return,
        };
        let child = std::process::Command::new(current.with_file_name("sillok-desktop"))
            .arg("--store")
            .arg(&self.path)
            .spawn();
        if let Ok(mut child) = child {
            let waiter = move || {
                if let Err(error) = child.wait() {
                    tracing::debug!(kind=?error.kind(),"Desktop exit unavailable");
                }
            };
            if let Err(error) = std::thread::Builder::new()
                .name("desktop-exit".into())
                .spawn(waiter)
            {
                tracing::debug!(kind=?error.kind(),"Desktop exit tracking unavailable");
            }
        }
    }

    /// The menu reveals no count, label or archive.
    fn status(&self) -> String {
        if self.muted {
            return "Reminders muted".into();
        }
        match self.wake {
            Some(ms) => match jiff::Timestamp::from_millisecond(ms) {
                Ok(time) => format!(
                    "Next reminder {}",
                    jiff::tz::TimeZone::system()
                        .to_datetime(time)
                        .strftime("%a %H:%M")
                ),
                Err(_) => "Next reminder unavailable".into(),
            },
            None => "No pending reminders".into(),
        }
    }

    /// Do not block the D-Bus event thread.
    fn signal(&self, event: Event) {
        if self.inbox.try_send(event).is_err() {
            tracing::warn!("Tray command unavailable");
        }
    }
}

impl Tray for Menu {
    fn id(&self) -> String {
        "dev.cyh.Sillok".into()
    }
    fn title(&self) -> String {
        "Sillok".into()
    }
    fn icon_name(&self) -> String {
        "view-task".into()
    }
    fn activate(&mut self, _x: i32, _y: i32) {
        self.open();
    }
    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![
            StandardItem {
                label: self.status(),
                enabled: false,
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: self.service.title().into(),
                enabled: false,
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Open Today".into(),
                activate: Box::new(|menu: &mut Menu| menu.open()),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: if self.muted {
                    "Resume reminders".into()
                } else {
                    "Mute here".into()
                },
                activate: Box::new(|menu: &mut Menu| menu.signal(Event::Mute)),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Lock vault and quit helper (stops reminders)".into(),
                activate: Box::new(|menu: &mut Menu| menu.signal(Event::Quit)),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// A missing tray service does not disable native notification actions.
pub async fn register(inbox: Inbox, path: PathBuf) -> Option<ksni::Handle<Menu>> {
    let menu = Menu {
        inbox,
        path,
        wake: None,
        muted: false,
        service: Default::default(),
    };
    match menu.spawn().await {
        Ok(handle) => Some(handle),
        Err(_) => {
            tracing::debug!("Status notifier service unavailable");
            None
        }
    }
}
