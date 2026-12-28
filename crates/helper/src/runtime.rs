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
    let ca = match service_ca() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    use sillok_replica::worker::Route;
    let route = match std::env::var_os("SILLOK_SERVICE_SOCKET") {
        Some(path) => match Route::socket(PathBuf::from(path)) {
            Ok(value) => value,
            Err(_) => {
                return Err(Error::invalid(
                    "service_socket",
                    "Expected an absolute Unix socket path.",
                ));
            }
        },
        None => Route::default(),
    };
    let local_relay = route.is_local();
    let vault = match credentials::open(&path, &start) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let desktop = start.desktop;
    drop(start);
    let (server, registration) = match Server::bind(vault.profile()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let (inbox, incoming) = crossbeam_channel::bounded(64);
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(6)
        .thread_name("sillok-io")
        .build()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    #[cfg(target_os = "linux")]
    let screens = match runtime.block_on(platform::session::observe(&inbox)) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    #[cfg(windows)]
    let (screens, pump) = match runtime.block_on(platform::win_privacy::observe(&inbox, &path)) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    #[cfg(not(any(target_os = "linux", windows)))]
    let screens = crate::privacy::Screens::default();
    let replies = match ipc::start(server, inbox.clone()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let (platform, commands) = mpsc::channel(128);
    let (timer, deadlines) = watch::channel(Deadline {
        at: None,
        serial: 0,
    });
    let (sync, updates) = sillok_replica::queue::channel();
    let storage = inbox.clone();
    let gateway =
        sillok_replica::store::Store::new(move |job| storage.try_send(Event::Sync(job)).is_ok());
    let worker = sillok_replica::worker::Worker::new(updates, gateway, ca).via(route);
    let outputs = Outputs {
        local_relay,
        sync,
        platform,
        timer,
        replies,
    };
    let mut owner = match Owner::new(vault, outputs, screens) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let (finished, done) = crossbeam_channel::bounded(1);
    let driver = move || {
        runtime.block_on(async {
            let synchronization = tokio::spawn(worker.run());
            tokio::spawn(scheduler::watch(deadlines, inbox.clone()));
            tokio::spawn(shutdown(inbox.clone()));
            #[cfg(target_os = "linux")]
            platform::linux::run(commands, inbox.clone(), path).await;
            #[cfg(target_os = "macos")]
            platform::apple::run(commands, inbox.clone(), path).await;
            #[cfg(windows)]
            platform::microsoft::run(commands, inbox.clone(), path).await;
            synchronization.abort();
            if let Err(error) = synchronization.await
                && !error.is_cancelled()
            {
                tracing::warn!(kind = "panicked", "Synchronization worker stopped");
            }
            if inbox.try_send(Event::Quit).is_err() {
                tracing::debug!("Storage owner already stopped");
            }
        });
        // Wait for bounded signing work to release all secret material before lock acknowledgement.
        drop(runtime);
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
    tracing::info!("Helper ready");
    let response = owner.run(incoming);
    let prompt = if desktop && owner.prompt {
        Some(owner.vault.path().to_owned())
    } else {
        None
    };
    owner.stop();
    match registration.close() {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    drop(owner);
    #[cfg(windows)]
    drop(pump);
    if done.recv_timeout(Duration::from_secs(12)).is_err() {
        return Err(Error::operation(
            "lock_pending",
            "Helper stopped before lock acknowledgement.",
        ));
    }
    tracing::info!("Vault sealed");
    if let Some(path) = prompt {
        // The endpoint and its keys are gone. A closed window gets one password prompt.
        let result = std::env::current_exe().and_then(|exe| {
            std::process::Command::new(
                exe.with_file_name(format!("sillok-desktop{}", std::env::consts::EXE_SUFFIX)),
            )
            .arg("--store")
            .arg(path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .spawn()
        });
        if let Err(error) = result {
            tracing::warn!(kind=?error.kind(),"Cannot show unlock window");
        }
    }
    if let Some((responder, reply)) = response {
        match responder.send(&reply) {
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
                // Dropping the last lock transition could leave private reads exposed.
                // The owner drops its receiver on exit, releasing any blocked sender.
                if matches!(value, Event::Screen(..) | Event::Lock) {
                    channel.send(value).is_ok()
                } else {
                    channel.send_timeout(value, Duration::from_secs(5)).is_ok()
                }
            })
            .await;
            if !matches!(result, Ok(true)) {
                tracing::warn!("Local event queue saturated");
            }
        }
    }
}

/// A local PEM bundle replaces public roots for private deployments. Never silently ignore a bad file.
fn service_ca() -> Result<Option<Vec<u8>>, Error> {
    use std::io::Read;
    let Some(path) = std::env::var_os("SILLOK_SERVICE_CA") else {
        return Ok(None);
    };
    let file = match std::fs::File::open(path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut bytes = Vec::new();
    match file.take(262145).read_to_end(&mut bytes) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    if bytes.is_empty() || bytes.len() > 262144 {
        return Err(Error::invalid(
            "tls_policy",
            "Invalid private trust bundle.",
        ));
    }
    Ok(Some(bytes))
}
