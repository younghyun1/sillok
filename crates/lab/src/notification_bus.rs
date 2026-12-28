//! A lab-only notification daemon on a new private D-Bus session.
//! It cannot reach the host desktop and records no content or user titles.
use crate::Result;
use jiff::Timestamp;
use std::{
    collections::HashMap,
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    sync::mpsc,
};
use zbus::{Connection, OwnedVariant, connection::Builder};

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

struct Service {
    tx: mpsc::Sender<Event>,
    last: u32,
}

enum Event {
    Sent(u32, Timestamp),
    Removed(u32, Instant),
    Invalid,
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Service {
    /// Advertise action support. The helper must supply the three private controls.
    fn get_capabilities(&self) -> Vec<String> {
        vec!["actions".into(), "body-markup".into(), "sound".into()]
    }

    /// These arguments follow the notification specification's wire signature.
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &mut self,
        app: &str,
        replace: u32,
        _icon: &str,
        title: &str,
        body: &str,
        actions: Vec<String>,
        hints: HashMap<String, OwnedVariant>,
        _timeout: i32,
    ) -> zbus::fdo::Result<u32> {
        self.last = self.last.saturating_add(1);
        let ok = app == "Sillok"
            && replace == 0
            && title == "Sillok"
            && body == "Water the seedlings"
            && hints
                .get("sound-name")
                .is_some_and(|v| matches!(<&str>::try_from(v), Ok("message-new-instant")))
            && actions == ["done", "Done", "snooze", "Snooze", "skip", "Skip"];
        let event = if ok {
            Event::Sent(self.last, Timestamp::now())
        } else {
            Event::Invalid
        };
        match self.tx.try_send(event) {
            Ok(()) => Ok(self.last),
            Err(_) => Err(zbus::fdo::Error::Failed(
                "notification queue overflow".into(),
            )),
        }
    }

    /// Measure when a removal reaches the service, excluding any OS rendering.
    fn close_notification(&self, id: u32) -> zbus::fdo::Result<()> {
        match self.tx.try_send(Event::Removed(id, Instant::now())) {
            Ok(()) => Ok(()),
            Err(_) => Err(zbus::fdo::Error::Failed(
                "cancellation queue overflow".into(),
            )),
        }
    }
}

/// Each helper has an independent bus and notification ID space.
pub struct Bus {
    pub address: String,
    pub(super) conn: Connection,
    pub(super) screens: std::sync::Arc<crate::screens::Screens>,
    events: mpsc::Receiver<Event>,
    _daemon: Child,
}

impl Bus {
    /// A fresh address with no service directories prevents activation of the host's session tools.
    pub async fn start() -> Result<Self> {
        let config = match tokio::task::spawn_blocking(private_config).await {
            Ok(Ok(value)) => value,
            Ok(Err(error)) => return Err(error),
            Err(error) => return Err(error.into()),
        };
        let mut daemon = match Command::new("dbus-daemon")
            .arg("--config-file")
            .arg(config.path())
            .args(["--nofork", "--print-address=1"])
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let Some(stdout) = daemon.stdout.take() else {
            return Err(anyhow::anyhow!("no bus address pipe"));
        };
        let first = match tokio::time::timeout(
            Duration::from_secs(5),
            BufReader::new(stdout).lines().next_line(),
        )
        .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let line = match first {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let Some(address) = line else {
            return Err(anyhow::anyhow!("private bus did not start"));
        };
        if !address.starts_with("unix:") || address.contains(';') {
            return Err(anyhow::anyhow!("expected one local bus endpoint"));
        }
        drop(config);
        let (tx, events) = mpsc::channel(16);
        let screens = std::sync::Arc::new(crate::screens::Screens::default());
        let conn = match screens
            .serve(
                Builder::address(address.as_str())
                    .name(SERVICE)
                    .serve_at(PATH, Service { tx, last: 0 }),
            )
            .build()
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
            address,
            conn,
            screens,
            events,
            _daemon: daemon,
        })
    }

    /// No polling. Failure, a closed daemon or an unexpected event all stop the trial.
    async fn next(&mut self) -> Result<Event> {
        let event = match tokio::time::timeout(Duration::from_secs(15), self.events.recv()).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match event {
            Some(Event::Invalid) => Err(anyhow::anyhow!(
                "private text or notification actions differed"
            )),
            Some(value) => Ok(value),
            None => Err(anyhow::anyhow!("notification bus was closed")),
        }
    }

    /// Require the next event to be a single notification submission.
    pub async fn submitted(&mut self) -> Result<(u32, Timestamp)> {
        let event = match self.next().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match event {
            Event::Sent(id, at) => Ok((id, at)),
            _ => Err(anyhow::anyhow!("expected an alarm submission")),
        }
    }

    /// Verify the OS handle so an unrelated cancellation cannot count as a sample.
    pub async fn removed(&mut self, expected: u32) -> Result<Instant> {
        let event = match self.next().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match event {
            Event::Removed(id, at) if id == expected => Ok(at),
            _ => Err(anyhow::anyhow!(
                "unexpected alarm cancellation or duplicate submission"
            )),
        }
    }

    /// Replay the same button signal as a desktop notification center.
    pub async fn done(&self, id: u32) -> Result<Instant> {
        let instant = Instant::now();
        match self
            .conn
            .emit_signal(None::<&str>, PATH, SERVICE, "ActionInvoked", &(id, "done"))
            .await
        {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(instant)
    }
}

/// Grant only a private session to clients on this UID. No host notification activation.
fn private_config() -> Result<tempfile::NamedTempFile> {
    use std::io::Write;
    let mut file = match tempfile::NamedTempFile::new() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match file.write_all(
        br#"<busconfig>
<type>session</type><listen>unix:tmpdir=/tmp</listen><auth>EXTERNAL</auth>
<policy context="default">
  <allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/>
</policy>
</busconfig>"#,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(file)
}
