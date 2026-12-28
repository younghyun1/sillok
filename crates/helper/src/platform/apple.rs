//! Paired, signed macOS status item and notification process with an anonymous control pipe.

use crate::{
    event::{Event, Inbox, Platform},
    runtime::send,
};
use serde::Deserialize;
use serde_json::json;
use sillok::{local::activation, vault::delivery::Click};
use std::{path::PathBuf, process::Stdio, sync::Arc};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::mpsc,
};
use uuid::Uuid;

/// The bridge has no profile keys or database access. It can only return typed, opaque actions.
#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum Message {
    Action { handle: Uuid, click: Click },
    Withdrawn { handle: Uuid },
    Submitted { handle: Uuid, ok: bool },
    Screen { locked: bool },
    Reconcile,
    Mute,
    Quit,
    Open,
    Fault,
}

/// Relaunch a failed adapter only on new activity.
pub async fn run(mut commands: mpsc::Receiver<Platform>, inbox: Inbox, path: PathBuf) {
    let path: Arc<std::path::Path> = path.into();
    let mut retry = false;
    loop {
        match bridge(&mut commands, &inbox, &path, retry).await {
            Ok(()) => return,
            Err(_) => send(
                &inbox,
                Event::Fault(
                    "macOS notification bridge unavailable. Check the signed application bundle.",
                ),
            )
            .await,
        }
        retry = true;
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
            Some(Platform::Cancel(entry)) => forget(entry.handle).await,
            _ => {}
        }
    }
}

/// Never search PATH or accept commands from an application-controlled script.
async fn bridge(
    commands: &mut mpsc::Receiver<Platform>,
    inbox: &Inbox,
    path: &Arc<std::path::Path>,
    retry: bool,
) -> std::io::Result<()> {
    let current = match std::env::current_exe() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let binary = current
        .with_file_name("SillokReminders.app")
        .join("Contents/MacOS/SillokReminders");
    let mut child = match Command::new(binary)
        .arg("--pipe")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut writer = match child.stdin.take() {
        Some(value) => value,
        None => return Err(std::io::Error::other("stdin")),
    };
    let reader = match child.stdout.take() {
        Some(value) => value,
        None => return Err(std::io::Error::other("stdout")),
    };
    let mut input = BufReader::new(reader);
    let mut line = Vec::with_capacity(256);
    if retry {
        send(inbox, Event::Bridge).await;
    }
    loop {
        tokio::select! {
            next=commands.recv()=>{
                let closing=matches!(next,Some(Platform::Close)|None);
                let value=match next{
                    Some(Platform::Send(alert))=>{
                        let handle=alert.handle;
                        let store=Arc::clone(path);
                        let result=tokio::task::spawn_blocking(move||activation::register(handle,&store)).await;
                        if !matches!(result,Ok(Ok(()))){
                            send(inbox,Event::Submitted{handle,platform:None}).await;
                            continue;
                        }
                        json!({"op":"send","handle":handle,"strong":alert.strong,"fire":alert.fire,"sensitive":alert.sensitive,"title":alert.title.as_deref()})
                    },
                    Some(Platform::Test)=>json!({"op":"test"}),
                    Some(Platform::Cancel(entry))=>{
                        forget(entry.handle).await;
                        json!({"op":"cancel","handle":entry.handle})
                    },
                    Some(Platform::State{wake,muted,service})=>json!({"op":"state","wake":wake,"muted":muted,"service":service.title()}),
                    Some(Platform::Close)|None=>json!({"op":"close"})
                };
                let mut bytes=match serde_json::to_vec(&value){Ok(value)=>value,Err(error)=>return Err(std::io::Error::other(error))};
                bytes.push(b'\n');
                match writer.write_all(&bytes).await {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                if closing{
                    if tokio::time::timeout(std::time::Duration::from_secs(2),child.wait()).await.is_err(){tracing::warn!("Bridge exit timed out");}
                    return Ok(());
                }
            }
            message=read(&mut input,&mut line)=>{
                let message=match message{Ok(value)=>value,Err(error)=>return Err(error)};
                let event=match message{
                    Message::Action{handle,click}=>{forget(handle).await;Event::Action(handle,click)},
                    Message::Withdrawn{handle}=>Event::Withdrawn(handle),
                    Message::Submitted{handle,ok}=>{if !ok{forget(handle).await;}Event::Submitted{handle,platform:ok.then(||handle.to_string())}},
                    Message::Mute=>Event::Mute,Message::Quit=>Event::Lock,
                    Message::Screen{locked}=>Event::Screen(crate::privacy::Source::Session, locked),Message::Reconcile=>Event::Reconcile,
                    Message::Fault=>Event::Fault("Check macOS notification permissions."),
                    Message::Open=>{
                        if let Ok(mut child)=Command::new(current.with_file_name("sillok-desktop")).arg("--store").arg(path.as_ref()).spawn(){
                            tokio::spawn(async move{if child.wait().await.is_err(){tracing::debug!("Desktop exit unavailable");}});
                        }
                        continue
                    }
                };
                send(inbox,event).await;
            }
        }
    }
}

/// The line buffer survives cancellation of the read branch during an outgoing request.
async fn read(
    reader: &mut BufReader<tokio::process::ChildStdout>,
    line: &mut Vec<u8>,
) -> std::io::Result<Message> {
    let budget = 1024_usize.saturating_sub(line.len());
    let count = match reader.take(budget as u64).read_until(b'\n', line).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if count == 0 || !line.ends_with(b"\n") {
        return Err(std::io::Error::other("notification bridge closed"));
    }
    let value = serde_json::from_slice(line);
    line.clear();
    match value {
        Ok(value) => Ok(value),
        Err(error) => Err(std::io::Error::other(error)),
    }
}

/// Remove only the private routing marker. SQLite remains the authority for durable expiry.
async fn forget(handle: Uuid) {
    if !matches!(
        tokio::task::spawn_blocking(move || activation::forget(handle)).await,
        Ok(Ok(()))
    ) {
        tracing::debug!("Activation cleanup unavailable");
    }
}
