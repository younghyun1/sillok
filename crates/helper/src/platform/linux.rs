//! Direct freedesktop notifications. Stable app actions are mapped to expiring local handles.

use super::{session, tray};
use crate::{
    event::{Event, Inbox, Platform},
    runtime::send,
};
use futures_util::StreamExt;
use sillok::vault::delivery::{Alert, Click};
use std::{collections::HashMap, path::PathBuf, time::Duration};
use tokio::{sync::mpsc, time::timeout};
use uuid::Uuid;
use zbus::{Connection, Proxy, Variant};

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// The platform adapter is isolated from the owner. A minimal session can still serve CLI requests.
pub async fn run(mut commands: mpsc::Receiver<Platform>, inbox: Inbox, path: PathBuf) {
    tokio::spawn(session::power(inbox.clone()));
    tokio::spawn(session::timezone(inbox.clone()));
    tokio::spawn(session::screen(
        inbox.clone(),
        "org.freedesktop.ScreenSaver",
        "/org/freedesktop/ScreenSaver",
    ));
    tokio::spawn(session::screen(
        inbox.clone(),
        "org.gnome.ScreenSaver",
        "/org/gnome/ScreenSaver",
    ));
    let tray = tray::register(inbox.clone(), path).await;
    loop {
        match connected(&mut commands, &inbox, tray.as_ref()).await {
            Ok(()) => return,
            Err(_) => {
                send(
                    &inbox,
                    Event::Fault("Notification service unavailable. Check the desktop session."),
                )
                .await
            }
        }
        // Reconnect only for real work. No D-Bus polling on a headless system.
        match commands.recv().await {
            None | Some(Platform::Close) => return,
            Some(Platform::Send(alert)) => {
                send(
                    &inbox,
                    Event::Submitted {
                        handle: alert.handle,
                        platform: None,
                    },
                )
                .await
            }
            Some(Platform::Cancel(entry)) => send(&inbox, Event::Withdrawn(entry.handle)).await,
            Some(Platform::State { .. } | Platform::Test) => {}
        }
    }
}

/// Subscribe to callbacks before the first request. Never interpret a timeout as Done.
async fn connected(
    commands: &mut mpsc::Receiver<Platform>,
    inbox: &Inbox,
    tray: Option<&ksni::Handle<tray::Menu>>,
) -> zbus::Result<()> {
    let bus = match Connection::session().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let proxy = match Proxy::new(&bus, SERVICE, PATH, SERVICE).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut actions = match proxy.receive_signal("ActionInvoked").await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut closed = match proxy.receive_signal("NotificationClosed").await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut live = HashMap::<u32, (Uuid, bool)>::new();
    loop {
        tokio::select! {
            command=commands.recv()=>match command{
                None|Some(Platform::Close)=>{
                    for id in live.keys(){close(&proxy,*id).await;}
                    return Ok(());
                }
                Some(Platform::State{wake,muted,service})=>{
                    if let Some(handle)=tray{
                        let result=handle.update(|menu|{menu.wake=wake;menu.muted=muted;menu.service=service;}).await;
                        if result.is_none(){tracing::debug!("Tray disconnected");}
                    }
                }
                Some(Platform::Send(alert))=>{
                    let mut platform=None;
                    if live.len()<128 && let Ok(Ok((id,supported)))=timeout(Duration::from_secs(4),notify(&proxy,Some(&alert))).await{
                        live.insert(id,(alert.handle,alert.review));
                        platform=Some(id.to_string());
                        if !supported{send(inbox,Event::Fault("This desktop has no notification buttons. Use Today to act.")).await;}
                    }
                    send(inbox,Event::Submitted{handle:alert.handle,platform}).await;
                }
                Some(Platform::Cancel(entry))=>{
                    if let Some(id)=entry.platform.as_deref().and_then(|v|v.parse::<u32>().ok())
                        && live.get(&id).is_some_and(|(handle,_)|*handle==entry.handle){
                        live.remove(&id);
                        close(&proxy,id).await;
                    }
                    send(inbox,Event::Withdrawn(entry.handle)).await;
                }
                Some(Platform::Test)=>{
                    if !matches!(timeout(Duration::from_secs(4),notify(&proxy,None)).await,Ok(Ok(_))){
                        send(inbox,Event::Fault("The notification test failed. Check desktop permissions.")).await;
                    }
                }
            },
            message=actions.next()=>{
                let message=match message{Some(value)=>value,None=>return Err(zbus::Error::Failure("notification stream closed".into()))};
                if let Ok((id,choice))=message.body().deserialize::<(u32,String)>()&&let Some((handle,review))=live.get(&id).copied(){
                    if review {
                        if choice=="default"&&let Some(tray)=tray {let _opened=tray.update(|menu|menu.open()).await;}
                        continue;
                    }
                    let click=match choice.as_str(){"done"=>Click::Done,"snooze"=>Click::Snooze,"skip"=>Click::Skip,"stop"=>Click::Dismiss,_=>continue};
                    live.remove(&id);
                    close(&proxy,id).await;
                    send(inbox,Event::Action(handle,click)).await;
                }
            },
            message=closed.next()=>{
                let message=match message{Some(value)=>value,None=>return Err(zbus::Error::Failure("notification stream closed".into()))};
                if let Ok((id,reason))=message.body().deserialize::<(u32,u32)>()&&let Some((handle,false))=live.remove(&id)&&reason==2{
                    send(inbox,Event::Action(handle,Click::Dismiss)).await;
                }
            }
        }
    }
}

/// Strong alerts opt in to the desktop alarm sound. Focus and system policy remain authoritative.
async fn notify(proxy: &Proxy<'_>, alert: Option<&Alert>) -> zbus::Result<(u32, bool)> {
    let capabilities: Vec<String> = match proxy.call("GetCapabilities", &()).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let supported = capabilities.iter().any(|s| s == "actions");
    let strong = alert.is_some_and(|value| value.strong);
    let mut hints = HashMap::<&str, Variant<'_>>::new();
    hints.insert("desktop-entry", Variant::from("dev.cyh.Sillok"));
    hints.insert("urgency", Variant::from(if strong { 2_u8 } else { 1_u8 }));
    if strong {
        hints.insert("sound-name", Variant::from("alarm-clock-elapsed"));
    }
    let mut actions = Vec::<&str>::new();
    let review = alert.is_some_and(|value| value.review);
    if supported && review {
        actions.extend(["default", "Open Sillok"]);
    } else if supported && alert.is_some() {
        actions.extend(["done", "Done", "snooze", "Snooze", "skip", "Skip"]);
        if strong {
            actions.extend(["stop", "Stop"]);
        }
    }
    let body = if review {
        "Open Reminders in Sillok to review overdue items."
    } else if alert.is_some() {
        "A reminder is due."
    } else {
        "Test notification received."
    };
    let lifetime = if strong { 30000_i32 } else { 15000_i32 };
    let id: u32 = match proxy
        .call(
            "Notify",
            &(
                "Sillok",
                0_u32,
                "view-task",
                "Sillok",
                body,
                actions,
                hints,
                lifetime,
            ),
        )
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok((id, supported))
}

/// Some servers already withdrew a banner when the callback arrived.
async fn close(proxy: &Proxy<'_>, id: u32) {
    if !matches!(
        timeout(
            Duration::from_secs(2),
            proxy.call::<_, _, ()>("CloseNotification", &(id,))
        )
        .await,
        Ok(Ok(()))
    ) {
        tracing::debug!("Banner was unavailable for withdrawal");
    }
}
