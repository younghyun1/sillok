//! Session lifecycle events from the desktop and system bus.

use crate::{
    event::{Event, Inbox},
    runtime::send,
};
use futures_util::StreamExt;
use zbus::{Connection, Proxy};

/// Desktop environments that support the screensaver interface signal locking here.
pub async fn screen(inbox: Inbox, interface: &'static str, path: &'static str) -> zbus::Result<()> {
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
    if let Ok(true) = proxy.call::<_, _, bool>("GetActive", &()).await {
        send(&inbox, Event::Screen(true)).await;
    }
    while let Some(message) = signals.next().await {
        if let Ok(active) = message.body().deserialize::<bool>() {
            send(&inbox, Event::Screen(active)).await;
        }
    }
    Ok(())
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
