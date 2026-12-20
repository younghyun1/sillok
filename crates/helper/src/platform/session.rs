//! Session lifecycle events from the desktop and system bus.

use crate::{
    event::{Event, Inbox},
    privacy::{Screens, Source},
    runtime::send,
};
use futures_util::StreamExt;
use zbus::{Connection, Proxy};

/// Establish listeners and read their initial values before serving the first local request.
/// Desktop shell interfaces are optional. Never activate a screensaver just to query it.
pub(crate) async fn observe(inbox: &Inbox) -> Result<Screens, sillok::error::SillokError> {
    let setup = async {
        tokio::join!(
            screen(
                inbox.clone(),
                Source::Freedesktop,
                "org.freedesktop.ScreenSaver",
                "/org/freedesktop/ScreenSaver"
            ),
            screen(
                inbox.clone(),
                Source::Gnome,
                "org.gnome.ScreenSaver",
                "/org/gnome/ScreenSaver"
            ),
            login(inbox.clone())
        )
    };
    let (desktop, gnome, session) = match tokio::time::timeout(
        std::time::Duration::from_secs(2),
        setup,
    )
    .await
    {
        Ok(states) => states,
        Err(_) => {
            return Err(sillok::error::SillokError::operation(
                "screen_state_timeout",
                "The desktop session did not answer in time. Check your session and unlock again.",
            ));
        }
    };
    let mut locks = Screens::default();
    for (source, status) in [
        (Source::Freedesktop, desktop),
        (Source::Gnome, gnome),
        (Source::Session, session),
    ] {
        match status {
            Ok(locked) => {
                locks.update(source, locked);
            }
            Err(_) => tracing::debug!(source=?source,"Session observer unavailable"),
        }
    }
    Ok(locks)
}

/// Subscribe before requesting the current state so an intervening lock stays queued.
async fn screen(
    inbox: Inbox,
    source: Source,
    interface: &'static str,
    path: &'static str,
) -> zbus::Result<bool> {
    let bus = match Connection::session().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let proxy = match Proxy::new(&bus, interface, path, interface).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut signals = match proxy.receive_signal("ActiveChanged").await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let current = proxy
        .call_with_flags::<_, _, bool>("GetActive", zbus::proxy::MethodFlags::NO_AUTO_START, &())
        .await;
    tokio::spawn(async move {
        while let Some(message) = signals.next().await {
            if let Ok(active) = message.body().deserialize::<bool>() {
                send(&inbox, Event::Screen(source, active)).await;
            }
        }
    });
    match current {
        Ok(value) => Ok(value == Some(true)),
        Err(error) => Err(error),
    }
}

/// Follow only this process's login session when logind knows it.
async fn login(inbox: Inbox) -> zbus::Result<bool> {
    let bus = match Connection::system().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let manager = match Proxy::new(
        &bus,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )
    .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let path: zbus::OwnedObjectPath = match manager
        .call("GetSessionByPID", &(std::process::id(),))
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    drop(manager);
    let proxy = match Proxy::new_owned(
        bus,
        "org.freedesktop.login1",
        path,
        "org.freedesktop.login1.Session",
    )
    .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut locks = proxy.receive_property_changed::<bool>("LockedHint").await;
    let current = match proxy.get_property::<bool>("LockedHint").await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    tokio::spawn(async move {
        while let Some(change) = locks.next().await {
            match change.get().await {
                Ok(locked) => send(&inbox, Event::Screen(Source::Session, locked)).await,
                Err(_) => tracing::debug!("Session lock update unavailable"),
            }
        }
    });
    Ok(current)
}

/// Reconcile after sleep. A realtime timer can signal at nearly the same instant, which is idempotent.
pub async fn power(inbox: Inbox) -> zbus::Result<()> {
    let bus = match Connection::system().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let proxy = match Proxy::new(
        &bus,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )
    .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut signals = match proxy.receive_signal("PrepareForSleep").await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    while let Some(message) = signals.next().await {
        if let Ok(false) = message.body().deserialize::<bool>() {
            send(&inbox, Event::Reconcile).await;
        }
    }
    Ok(())
}

/// Reload timezone-dependent pending requests. The shared schedule zone itself never changes silently.
pub async fn timezone(inbox: Inbox) -> zbus::Result<()> {
    let bus = match Connection::system().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let proxy = match Proxy::new(
        &bus,
        "org.freedesktop.timedate1",
        "/org/freedesktop/timedate1",
        "org.freedesktop.timedate1",
    )
    .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut changes = proxy.receive_property_changed::<String>("Timezone").await;
    while changes.next().await.is_some() {
        send(&inbox, Event::Reconcile).await;
    }
    Ok(())
}
