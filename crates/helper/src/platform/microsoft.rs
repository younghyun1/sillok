//! Packaged Windows toast actions activate the registered local protocol, even after the GUI exits.

use crate::{
    event::{Event, Inbox, Platform},
    runtime::send,
};
use sillok::vault::delivery::Alert;
use std::path::PathBuf;
use tokio::sync::mpsc;
use windows::{
    Data::Xml::Dom::XmlDocument,
    UI::Notifications::{ToastNotification, ToastNotificationManager},
    core::HSTRING,
};

/// Initialize WinRT on the single platform runtime thread.
pub async fn run(mut commands: mpsc::Receiver<Platform>, inbox: Inbox, path: PathBuf) {
    use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
    // SAFETY: runtime is current-thread, with one matching uninitialization below.
    let initialized = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
    super::win_session::start(inbox.clone(), path.clone());
    while let Some(command) = commands.recv().await {
        match command {
            Platform::Send(alert) => {
                let platform = match show(Some(&alert), &path) {
                    Ok(()) => Some(alert.handle.to_string()),
                    Err(_) => None,
                };
                send(
                    &inbox,
                    Event::Submitted {
                        handle: alert.handle,
                        platform,
                    },
                )
                .await;
            }
            Platform::Cancel(entry) => {
                if let Err(error) = remove(entry.handle) {
                    tracing::debug!(code = error.code().0, "Toast withdrawal unavailable");
                }
                if let Err(error) = sillok::local::activation::forget(entry.handle) {
                    tracing::debug!(code = error.code(), "Activation cleanup unavailable");
                }
                send(&inbox, Event::Withdrawn(entry.handle)).await;
            }
            Platform::Test => {
                if show(None, &path).is_err() {
                    send(
                        &inbox,
                        Event::Fault(
                            "Windows denied the test notification. Check notification settings.",
                        ),
                    )
                    .await;
                }
            }
            Platform::State {
                wake,
                muted,
                service,
            } => super::win_session::status(wake, muted, service),
            Platform::Close => break,
        }
    }
    if initialized {
        // SAFETY: paired with successful RoInitialize on this thread.
        unsafe { RoUninitialize() };
    }
}

/// Both tag and group are limited to 16 characters. Use both halves of the opaque handle.
fn tags(id: uuid::Uuid) -> (HSTRING, HSTRING) {
    let hex = id.simple().to_string();
    let (tag, group) = hex.split_at(16);
    (HSTRING::from(tag), HSTRING::from(group))
}

/// XML interpolation is restricted to UUIDs and fixed application literals.
fn show(alert: Option<&Alert>, path: &std::path::Path) -> windows::core::Result<()> {
    let mut scenario = "";
    let mut actions = String::new();
    let mut audio = "";
    if let Some(value) = alert
        && !value.review
    {
        if sillok::local::activation::register(value.handle, path).is_err() {
            return Err(windows::core::Error::from_thread());
        }
        let id = value.handle;
        if value.strong {
            scenario = " scenario=\"alarm\" duration=\"long\"";
            audio = "<audio src=\"ms-winsoundevent:Notification.Looping.Alarm\" loop=\"true\"/>";
        }
        actions.push_str("<actions>");
        for (label, name) in [("Done", "done"), ("Snooze", "snooze"), ("Skip", "skip")] {
            actions.push_str(&format!(r#"<action activationType="protocol" content="{label}" arguments="sillok://reminder/{id}/{name}"/>"#));
        }
        actions.push_str("</actions>");
    }
    let body = if alert.is_some_and(|value| value.review) {
        "Open Reminders in Sillok to review overdue items."
    } else if alert.is_some() {
        "A reminder is due."
    } else {
        "Test notification received."
    };
    let xml = format!(
        r#"<toast{scenario}><visual><binding template="ToastGeneric"><text>Sillok</text><text>{body}</text></binding></visual>{actions}{audio}</toast>"#
    );
    let doc = match XmlDocument::new() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match doc.LoadXml(&HSTRING::from(xml)) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let toast = match ToastNotification::CreateToastNotification(&doc) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if let Some(value) = alert {
        let (tag, group) = tags(value.handle);
        match toast.SetTag(&tag) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match toast.SetGroup(&group) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let notifier = match ToastNotificationManager::CreateToastNotifier() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    notifier.Show(&toast)
}

/// Remove one item without touching notifications from any other profile.
fn remove(id: uuid::Uuid) -> windows::core::Result<()> {
    let history = match ToastNotificationManager::History() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let (tag, group) = tags(id);
    history.RemoveGroupedTag(&tag, &group)
}
