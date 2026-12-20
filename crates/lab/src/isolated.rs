//! Isolation prevents the database and TLS server affecting client RSS.
use crate::{Result, measure::Setup};
use std::process::Stdio;
use tokio::{io::AsyncWriteExt, process::Command};
use zeroize::Zeroizing;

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
        return Err("missing child pipe".into());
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
        return Err("isolated client failed".into());
    }
    let report = match serde_json::from_slice(&output.stdout) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(report)
}
