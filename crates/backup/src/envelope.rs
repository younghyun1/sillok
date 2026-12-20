//! Delegate hybrid encryption to the reference age tool. Plaintext only traverses anonymous pipes.
use crate::error::{Error, Result};
use std::{ffi::OsStr, path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    time::timeout,
};
use zeroize::Zeroizing;

pub const MAX_PLAIN: usize = 2 * 1024 * 1024;
pub const MAX_SEALED: usize = MAX_PLAIN + 8192;

/// Use the operator's executable path without passing ambient secrets to child processes.
pub fn tool(name: &str) -> Command {
    let mut cmd = Command::new(name);
    cmd.env_clear()
        .env("LC_ALL", "C")
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(path) = std::env::var_os("PATH") {
        cmd.env("PATH", path);
    }
    cmd
}

/// Read and write concurrently. Neither a large object nor a malicious header can fill a pipe forever.
pub async fn pipe(
    mut tool: Command,
    bytes: &[u8],
    limit: usize,
    prefix_only: bool,
) -> Result<Zeroizing<Vec<u8>>> {
    let mut child = match tool.stdin(Stdio::piped()).spawn() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (Some(mut writer), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(Error::Worker);
    };
    let write = async move {
        let result = writer.write_all(bytes).await;
        drop(writer);
        match result {
            Err(error) if prefix_only && error.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
            other => other,
        }
    };
    let mut reader = stdout.take(limit as u64 + 1);
    let mut output = Zeroizing::new(Vec::with_capacity(limit + 1));
    match tokio::try_join!(write, reader.read_to_end(&mut output)) {
        Ok(((), n)) if n <= limit => {}
        _ => return Err(Error::Worker),
    }
    match child.wait().await {
        Ok(status) if status.success() => Ok(output),
        _ => Err(Error::Worker),
    }
}

async fn age(options: &[&OsStr], bytes: &[u8], limit: usize) -> Result<Zeroizing<Vec<u8>>> {
    let mut cmd = tool("age");
    cmd.args(options);
    match timeout(Duration::from_secs(30), pipe(cmd, bytes, limit, false)).await {
        Ok(Ok(value)) if !value.is_empty() => Ok(value),
        Ok(_) => Err(Error::Age),
        Err(_) => Err(Error::Timeout),
    }
}

/// A fresh hybrid recipient stanza is mandatory. No plugin, passphrase or classical fallback.
pub async fn encrypt(recipient: &str, data: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    if data.is_empty() || data.len() > MAX_PLAIN {
        return Err(Error::Limit);
    }
    let limit = data.len() + MAX_SEALED - MAX_PLAIN;
    match age(&[OsStr::new("-r"), OsStr::new(recipient)], data, limit).await {
        Ok(value) if value.starts_with(b"age-encryption.org/v1\n-> mlkem768x25519 ") => Ok(value),
        Ok(_) => Err(Error::Age),
        Err(error) => Err(error),
    }
}

/// Only available to the offline export operation after signature and ciphertext verification.
pub async fn decrypt(identity: &Path, bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    if bytes.len() > MAX_SEALED {
        return Err(Error::Limit);
    }
    age(
        &[OsStr::new("-d"), OsStr::new("-i"), identity.as_os_str()],
        bytes,
        bytes.len().min(MAX_PLAIN),
    )
    .await
}
