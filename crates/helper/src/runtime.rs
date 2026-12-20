//! Desktop process lifetime and ownership boundaries.

use super::{
    credentials,
    event::{Deadline, Event, Inbox, Outputs},
    ipc,
    owner::Owner,
    platform, scheduler,
};
use sillok::{
    error::SillokError as Error,
    local::{api::Reply, channel::Server, frame, startup::Start},
};
use std::{path::PathBuf, process::ExitCode, time::Duration};
use tokio::sync::{mpsc, watch};

/// Before readiness, stdout is exclusively the inherited pipe back to the invoking application.
pub fn main() -> ExitCode {
    sillok::logging::ensure();
    let mut ready = false;
    match run(&mut ready) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(code = error.code(), "Helper stopped");
            if !ready
                && let Err(error) =
                    frame::send(&mut std::io::stdout(), &Reply::result(Err(error)), 65536)
            {
                tracing::debug!(code = error.code(), "Startup receiver went away");
            }
            ExitCode::FAILURE
        }
    }
}

/// Receive the initial secret only from the inherited, anonymous pipe.
fn run(ready: &mut bool) -> Result<(), Error> {
    let mut args = std::env::args_os().skip(1);
    let path = match (args.next(), args.next(), args.next(), args.next()) {
        (Some(flag), Some(path), Some(mode), None)
            if flag == "--store" && mode == "--inherited" =>
        {
            PathBuf::from(path)
        }
        _ => return Err(Error::Usage("Start with sillok vault unlock.".into())),
    };
    let start: Start = match frame::read(&mut std::io::stdin().lock(), 8192) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let vault = match credentials::open(&path, &start) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    drop(start);
    let (server, registration) = match Server::bind(vault.profile()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let (inbox, incoming) = crossbeam_channel::bounded(64);
    let replies = match ipc::start(server, inbox.clone()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let (platform, commands) = mpsc::channel(128);
    let (timer, deadlines) = watch::channel(Deadline {
        at: None,
        serial: 0,
    });
    let outputs = Outputs {
        platform,
        timer,
        replies,
    };
    let mut owner = match Owner::new(vault, outputs) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(6)
        .thread_name("sillok-io")
        .build()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (finished, done) = crossbeam_channel::bounded(1);
    let driver = move || {
        runtime.block_on(async {
            tokio::spawn(scheduler::watch(deadlines, inbox.clone()));
            tokio::spawn(shutdown(inbox.clone()));
            #[cfg(target_os = "linux")]
            platform::linux::run(commands, inbox.clone(), path).await;
            #[cfg(target_os = "macos")]
            platform::apple::run(commands, inbox.clone(), path).await;
            #[cfg(windows)]
            platform::microsoft::run(commands, inbox.clone(), path).await;
            if inbox.try_send(Event::Quit).is_err() {
                tracing::debug!("Storage owner already stopped");
            }
        });
        runtime.shutdown_timeout(Duration::from_secs(1));
        if finished.send(()).is_err() {
            tracing::debug!("Storage owner closed");
        }
    };
    match std::thread::Builder::new()
        .name("native-events".into())
        .spawn(driver)
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match frame::send(&mut std::io::stdout(), &Reply::Ok, 65536) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    *ready = true;
    let response = owner.run(incoming);
    owner.stop();
    match registration.close() {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    drop(owner);
    if done.recv_timeout(Duration::from_secs(4)).is_err() {
        tracing::warn!("Timed out while withdrawing system notifications");
    }
    if let Some(responder) = response {
        match responder.send(&Reply::Locked) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Honor service shutdown without turning an ordinary window close into a vault lock.
async fn shutdown(inbox: Inbox) {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = match signal(SignalKind::terminate()) {
            Ok(value) => value,
            Err(_) => return,
        };
        tokio::select! {_ = term.recv()=>{},_ = tokio::signal::ctrl_c()=>{}}
    }
    #[cfg(not(unix))]
    if tokio::signal::ctrl_c().await.is_err() {
        return;
    }
    send(&inbox, Event::Quit).await;
}

/// Keep the OS event loop responsive when the storage owner briefly fills its bounded queue.
pub async fn send(inbox: &Inbox, value: Event) {
    match inbox.try_send(value) {
        Ok(()) | Err(crossbeam_channel::TrySendError::Disconnected(_)) => {}
        Err(crossbeam_channel::TrySendError::Full(value)) => {
            let channel = inbox.clone();
            let result = tokio::task::spawn_blocking(move || {
                channel.send_timeout(value, Duration::from_secs(5))
            })
            .await;
            if !matches!(result, Ok(Ok(()))) {
                tracing::warn!("Local event queue saturated");
            }
        }
    }
}
