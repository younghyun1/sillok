//! Prepare a real shared stream, close both embedded clients and hand the
//! two encrypted profiles to independent installed helper processes.
use crate::{
    Result,
    installation::Installation,
    notification_bus::Bus,
    process::{Programs, Running},
    server::Lab,
};
use sillok::local::{
    api::{Reply, Request},
    channel::Client,
    network::{Control, Kind, Response},
};
use sillok_core::policy::{History, Role};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use uuid::Uuid;

/// Start with an empty shared list. Completing an occurrence requires a
/// signed invite and explicit participant acceptance on the second profile.
pub async fn prepare(lab: &Lab, quic: bool) -> Result<Uuid> {
    let first = match lab.bootstrap().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let a = match Installation::new(lab, "a", first, quic).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let code = match lab
        .relay
        .user(&a.access)
        .invite_account(Some("lab-b"))
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let b = match Installation::new(lab, "b", code, quic).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let reply = match a
        .client
        .request(Request::Archive {
            name: "Private bus fixture".into(),
            shared: true,
        })
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Reply::Archive(archive) = reply else {
        return Err(anyhow::anyhow!("missing archive"));
    };
    match a.control(Control::Publish { archive }).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match a.caught_up(archive, 1, 0).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let reply = match a
        .control(Control::Invite {
            archive,
            address: b.address,
            fingerprint: b.fingerprint.clone(),
            role: Role::Participant,
            history: History::Full,
        })
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Response::Published { scope, pin } = reply else {
        return Err(anyhow::anyhow!("missing invitation"));
    };
    match b
        .until("invitation", move |v| match v.connections() {
            Ok(c) => Ok(c.invitations.iter().any(|i| i.scope == scope)),
            Err(error) => Err(error),
        })
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match b
        .control(Control::Accept {
            stream: scope.stream,
            issuer: a.fingerprint.clone(),
            pin,
            name: "Shared".into(),
            kind: Kind::Shared,
        })
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match a.caught_up(archive, 2, 0).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match b.caught_up(archive, 2, 0).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match a.host.close().await {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match b.host.close().await {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match tokio::fs::write(lab.cluster.path().join("relay.pem"), lab.pem.as_bytes()).await {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(archive)
}

/// Test only the real helper and its public local API. No debug IPC commands.
pub struct Participant {
    process: Running,
    client: Arc<Client>,
    pub bus: Bus,
}

impl Participant {
    /// Bind a private, already-owned notification name before starting the helper.
    pub async fn start(home: &Path, name: &str, socket: bool) -> Result<Self> {
        let bus = match Bus::start().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        bus.screens.initially_locked();
        let address = bus.address.clone();
        let home = home.to_path_buf();
        let profile = home.join(format!("{name}.db"));
        let job = tokio::task::spawn_blocking(move || -> Result<_> {
            let exe = match std::env::current_exe() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let programs = Programs {
                home: &home,
                exe,
                profile,
                previous: PathBuf::new(),
            };
            let mut cmd = programs.command(&programs.sibling("sillok-helper"), &programs.profile);
            if socket {
                cmd.env("SILLOK_SERVICE_SOCKET", home.join("relay.sock"));
            }
            cmd.env("DBUS_SESSION_BUS_ADDRESS", &address)
                .env("DBUS_SYSTEM_BUS_ADDRESS", address)
                .env("SILLOK_SERVICE_CA", home.join("relay.pem"))
                .env_remove("DISPLAY")
                .env_remove("WAYLAND_DISPLAY");
            let (process, _) = match programs.launch(cmd) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let client = match Client::open(&programs.profile) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            Ok((process, Arc::new(client)))
        });
        let result = match job.await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let (process, client) = match result {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let participant = Self {
            process,
            client,
            bus,
        };
        // The very first request must observe the preexisting session lock.
        match crate::screens::unlock(&participant).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(participant)
    }

    /// Keep the isolated daemon and relay responsive while IPC blocks.
    pub async fn call(&self, request: Request) -> Result<Reply> {
        let client = Arc::clone(&self.client);
        let response = match tokio::task::spawn_blocking(move || client.call(&request)).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let reply = match response {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(reply)
    }

    /// Confirm the actual live transport to avoid mislabelling a fallback trial.
    pub async fn transport(&self, quic: bool, socket: bool) -> Result<()> {
        let reply = match self.call(Request::Connections).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Reply::Connections(c) = reply else {
            return Err(anyhow::anyhow!("missing service state"));
        };
        if !c.online || c.active_quic != quic || c.local_relay != socket || !c.strict {
            return Err(anyhow::anyhow!("unexpected live transport"));
        }
        Ok(())
    }

    /// Outside the action timing window, fence outstanding receipts before stopping the helper.
    pub async fn confirm(&self, archive: Uuid) -> Result<i64> {
        let response = match self
            .call(Request::Network(Box::new(Control::CatchUp)))
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if !matches!(response, Reply::Network(Response::Done)) {
            return Err(anyhow::anyhow!("final sync did not complete"));
        }
        let reply = match self.call(Request::Connections).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Reply::Connections(status) = reply else {
            return Err(anyhow::anyhow!("missing final connections"));
        };
        let Some(entry) = status.archives.iter().find(|d| d.scope.archive == archive) else {
            return Err(anyhow::anyhow!("missing shared archive"));
        };
        if entry.applied != 2
            || entry.devices != 2
            || entry.queued != 0
            || entry.acknowledged <= 0
            || entry
                .service
                .is_none_or(|head| head.position != entry.acknowledged)
        {
            return Err(anyhow::anyhow!("unconfirmed final receipt"));
        }
        Ok(entry.acknowledged)
    }

    /// Wait for the helper to release its keys, file locks and live stream.
    pub async fn stop(self) -> Result<()> {
        let reply = match self.call(Request::Lock).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if !matches!(reply, Reply::Locked) {
            return Err(anyhow::anyhow!("participant failed to lock"));
        }
        let mut process = self.process;
        let outcome = match tokio::task::spawn_blocking(move || process.0.wait()).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let exit = match outcome {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if !exit.success() {
            return Err(anyhow::anyhow!("participant failed to exit"));
        }
        Ok(())
    }
}
