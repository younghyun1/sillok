//! Isolation prevents the database and TLS server affecting client RSS.
use crate::{Result, measure::Setup};
use std::{io::Read, process::Stdio};
use tokio::{io::AsyncWriteExt, process::Command};
use zeroize::Zeroizing;

/// Keep lab worker counts and wakeup measurements comparable across hosts.
pub(crate) fn runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .worker_threads(2)
        .on_thread_unpark(crate::resources::unpark)
        .build()
}

/// Restrict access before publishing any socket or profile, even under a permissive umask.
pub(crate) fn workspace() -> tempfile::Builder<'static, 'static> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut builder = tempfile::Builder::new();
        builder.permissions(std::fs::Permissions::from_mode(0o700));
        builder
    }
    #[cfg(not(unix))]
    tempfile::Builder::new()
}

/// Install both handlers before PostgreSQL starts so a stop during startup can also drain the lab.
pub(crate) struct Stop {
    interactive: bool,
    #[cfg(unix)]
    terminate: tokio::signal::unix::Signal,
    #[cfg(unix)]
    interrupt: tokio::signal::unix::Signal,
}

impl Stop {
    /// Only an open-ended preview completes normally when its supervisor stops it.
    pub(crate) fn listen(command: &crate::Action) -> Result<Self> {
        #[cfg(unix)]
        use tokio::signal::unix::{SignalKind, signal};
        Ok(Self {
            interactive: matches!(
                command,
                crate::Action::Preview {
                    archive_rows: None,
                    ..
                }
            ),
            #[cfg(unix)]
            terminate: match signal(SignalKind::terminate()) {
                Ok(stream) => stream,
                Err(error) => return Err(error.into()),
            },
            #[cfg(unix)]
            interrupt: match signal(SignalKind::interrupt()) {
                Ok(stream) => stream,
                Err(error) => return Err(error.into()),
            },
        })
    }

    /// Return through the normal shutdown path without reporting an interrupted test as a pass.
    pub(crate) async fn wait(self) -> Result<()> {
        #[cfg(unix)]
        {
            let mut interrupt = self.interrupt;
            let mut terminate = self.terminate;
            let request = tokio::select! {
                signal = interrupt.recv() => signal,
                signal = terminate.recv() => signal,
            };
            if request.is_none() {
                return Err(anyhow::anyhow!("signal stream closed"));
            }
        }
        #[cfg(not(unix))]
        if let Err(error) = tokio::signal::ctrl_c().await {
            return Err(error.into());
        }
        if self.interactive {
            Ok(())
        } else {
            Err(anyhow::anyhow!("lab run interrupted"))
        }
    }
}

/// Pass the synthetic enrollment only through an inherited pipe.
pub(crate) async fn child(setup: Setup) -> Result<serde_json::Value> {
    let exe = match std::env::current_exe() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut process = match Command::new(exe)
        .arg("client")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Some(mut pipe) = process.stdin.take() else {
        return Err(anyhow::anyhow!("missing child pipe"));
    };
    let raw = match serde_json::to_vec(&setup) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let raw = Zeroizing::new(raw);
    match pipe.write_all(&raw).await {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    drop(pipe);
    let output = match process.wait_with_output().await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !output.status.success() {
        return Err(anyhow::anyhow!("isolated client failed"));
    }
    let report = match serde_json::from_slice(&output.stdout) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(report)
}

/// Only the parent process can supply the short-lived registration code.
pub(crate) async fn read() -> Result<Setup> {
    let job = tokio::task::spawn_blocking(|| {
        let mut bytes = Zeroizing::new(Vec::new());
        match std::io::stdin().lock().take(16384).read_to_end(&mut bytes) {
            Ok(_) => Ok(bytes),
            Err(error) => Err(error),
        }
    })
    .await;
    let data = match job {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let data = match data {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let setup: Setup = match serde_json::from_slice(&data) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    drop(data);
    Ok(setup)
}
#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn socket_directories_exclude_other_users() -> std::io::Result<()> {
        let dir = match super::workspace().tempdir() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let metadata = match dir.path().metadata() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(metadata.permissions().mode() & 0o777, 0o700);
        Ok(())
    }
}
