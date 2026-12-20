//! Isolation prevents the database and TLS server affecting client RSS.
use crate::{Result, measure::Setup};
use std::{io::Read, process::Stdio};
use tokio::{io::AsyncWriteExt, process::Command};
use zeroize::Zeroizing;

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
