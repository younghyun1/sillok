//! Private GNOME, freedesktop and login1 signals for the two-helper alarm drill.
use crate::{Result, participants::Participant};
use sillok::local::api::{Reply, Request};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
    time::Duration,
};
use tokio::sync::watch;
use zbus::{Connection, ObjectPath, Variant, connection::Builder};

const FDO: &str = "org.freedesktop.ScreenSaver";
const FDO_PATH: &str = "/org/freedesktop/ScreenSaver";
const GNOME: &str = "org.gnome.ScreenSaver";
const GNOME_PATH: &str = "/org/gnome/ScreenSaver";
const LOGIN: &str = "org.freedesktop.login1";
const SESSION: &str = "org.freedesktop.login1.Session";
const PATH: &str = "/org/freedesktop/login1/session/test";

#[derive(Clone, Copy)]
#[repr(u8)]
enum Source {
    Freedesktop = 1,
    Gnome = 2,
    Session = 4,
}

struct Freedesktop(Arc<Screens>);
struct Gnome(Arc<Screens>);
struct Login;
struct Session(Arc<Screens>);

#[zbus::interface(name = "org.freedesktop.ScreenSaver")]
impl Freedesktop {
    fn get_active(&self) -> bool {
        self.0.current(Source::Freedesktop)
    }
}

#[zbus::interface(name = "org.gnome.ScreenSaver")]
impl Gnome {
    fn get_active(&self) -> bool {
        self.0.current(Source::Gnome)
    }
}

#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl Login {
    #[zbus(name = "GetSessionByPID")]
    fn session(&self, _pid: u32) -> zbus::fdo::Result<ObjectPath<'static>> {
        match ObjectPath::try_from(PATH) {
            Ok(path) => Ok(path),
            Err(_) => Err(zbus::fdo::Error::Failed("Invalid session path".into())),
        }
    }
}

#[zbus::interface(name = "org.freedesktop.login1.Session")]
impl Session {
    #[zbus(property)]
    fn locked_hint(&self) -> bool {
        self.0.current(Source::Session)
    }
}

/// Return an up-to-date value even if the client requests a property again.
#[derive(Default)]
pub(super) struct Screens {
    locked: AtomicU8,
    observed: watch::Sender<u8>,
}

impl Screens {
    /// Set the initial state before the helper connects, without emitting a change.
    pub fn initially_locked(&self) {
        self.locked.store(Source::Session as u8, Ordering::Release);
    }

    fn current(&self, source: Source) -> bool {
        self.observed.send_modify(|seen| *seen |= source as u8);
        self.locked.load(Ordering::Acquire) & source as u8 != 0
    }

    pub fn serve<'a>(self: &Arc<Self>, builder: Builder<'a>) -> Builder<'a> {
        builder
            .name(FDO)
            .serve_at(FDO_PATH, Freedesktop(Arc::clone(self)))
            .name(GNOME)
            .serve_at(GNOME_PATH, Gnome(Arc::clone(self)))
            .name(LOGIN)
            .serve_at("/org/freedesktop/login1", Login)
            .serve_at(PATH, Session(Arc::clone(self)))
    }

    /// Wait for all initial observations before emitting changes.
    async fn ready(&self) -> Result<()> {
        let mut seen = self.observed.subscribe();
        match tokio::time::timeout(Duration::from_secs(5), seen.wait_for(|bits| *bits == 7)).await {
            Ok(Ok(_)) => Ok(()),
            _ => Err(anyhow::anyhow!(
                "incomplete lock observers: {}",
                *self.observed.borrow()
            )),
        }
    }

    async fn change(&self, conn: &Connection, source: Source, active: bool) -> Result<()> {
        if active {
            self.locked.fetch_or(source as u8, Ordering::Release);
        } else {
            self.locked.fetch_and(!(source as u8), Ordering::Release);
        }
        let (path, interface) = match source {
            Source::Gnome => (GNOME_PATH, GNOME),
            Source::Freedesktop => (FDO_PATH, FDO),
            Source::Session => {
                let changed = HashMap::from([("LockedHint", Variant::from(active))]);
                match conn
                    .emit_signal(
                        None::<&str>,
                        PATH,
                        "org.freedesktop.DBus.Properties",
                        "PropertiesChanged",
                        &(SESSION, changed, Vec::<&str>::new()),
                    )
                    .await
                {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                return Ok(());
            }
        };
        match conn
            .emit_signal(None::<&str>, path, interface, "ActiveChanged", &(active,))
            .await
        {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }
}

/// Probe a real protected read. Connection loss or any other rejection fails the exercise.
async fn hidden(client: &Participant) -> Result<bool> {
    match client.call(Request::State).await {
        Ok(Reply::State(_)) => Ok(false),
        Err(error)
            if error
                .downcast_ref::<sillok::error::SillokError>()
                .is_some_and(|e| e.code() == "screen_locked") =>
        {
            Ok(true)
        }
        Err(error) => Err(error),
        _ => Err(anyhow::anyhow!("unexpected profile state")),
    }
}

async fn state(client: &Participant, locked: bool) -> Result<()> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        let actual = match hidden(client).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if actual == locked {
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(anyhow::anyhow!("incorrect helper privacy state"));
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Prove each independent source works. Keep login1 locked across the remote action.
pub(super) async fn lock(client: &Participant) -> Result<()> {
    let bus = &client.bus;
    match bus.screens.ready().await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    for source in [Source::Freedesktop, Source::Gnome, Source::Session] {
        match bus.screens.change(&bus.conn, source, true).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match state(client, true).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match bus.screens.change(&bus.conn, source, false).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match state(client, false).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    match bus.screens.change(&bus.conn, Source::Session, true).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match state(client, true).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match bus.screens.change(&bus.conn, Source::Gnome, true).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match bus.screens.change(&bus.conn, Source::Gnome, false).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(())
}

/// An intervening desktop unlock must not expose private content while login1 remains locked.
pub(super) async fn unlock(client: &Participant) -> Result<()> {
    let pending = match hidden(client).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if !pending {
        return Err(anyhow::anyhow!(
            "desktop unlock overrode the active session lock"
        ));
    }
    // Exercise the cleared desktop's actual IPC subscription. No content may cross
    // while hidden, and the final unlock must wake a view without a generation change.
    let waiting = client.call(Request::WaitVisible);
    tokio::pin!(waiting);
    if tokio::time::timeout(Duration::from_millis(25), &mut waiting)
        .await
        .is_ok()
    {
        return Err(anyhow::anyhow!("Visibility wait returned before OS unlock"));
    }
    match client
        .bus
        .screens
        .change(&client.bus.conn, Source::Session, false)
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match tokio::time::timeout(Duration::from_secs(3), waiting).await {
        Ok(Ok(Reply::Changed(_))) => {}
        Ok(Err(error)) => return Err(error),
        _ => {
            return Err(anyhow::anyhow!(
                "Final OS unlock did not resume the desktop"
            ));
        }
    }
    state(client, false).await
}
