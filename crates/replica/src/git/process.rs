//! Bounded, noninteractive plumbing against a private bare cache. No working tree or repository scripts.

use crate::error::{Error, Result};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    time::timeout,
};
use url::Url;

/// Only explicit absolute file URLs, SSH and credential-free HTTPS URLs are accepted.
pub fn validate(remote: &str) -> Result<()> {
    if remote.len() > 4096
        || remote.contains(['\0', '\n', '\r', '\t', '\\'])
        || remote.trim() != remote
    {
        return Err(Error::Git("git_url"));
    }
    let url = match Url::parse(remote) {
        Ok(value) => value,
        Err(_) => return Err(Error::Git("git_url")),
    };
    if url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path().len() <= 1
    {
        return Err(Error::Git("git_url"));
    }
    match url.scheme() {
        "file" if url.host().is_none() && url.to_file_path().is_ok() => Ok(()),
        "https" if url.host().is_some() && url.username().is_empty() => Ok(()),
        "ssh" if url.host().is_some() && matches!(url.username(), "" | "git") => Ok(()),
        _ => Err(Error::Git("git_url")),
    }
}

/// The cache may contain ciphertext only. Refuse symbolic links and permissive existing directories.
pub struct Repo {
    pub dir: PathBuf,
}

impl Repo {
    pub async fn create(dir: &Path) -> Result<Self> {
        let path = dir.to_path_buf();
        let dir = match tokio::task::spawn_blocking(move || private(path)).await {
            Ok(Ok(value)) => value,
            Ok(Err(error)) => return Err(error),
            Err(_) => return Err(Error::Locked),
        };
        Ok(Self { dir })
    }

    /// Environment-supplied repository selectors must not redirect object or reference writes.
    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new("git");
        for (name, _) in std::env::vars_os() {
            if name.to_str().is_some_and(|v| v.starts_with("GIT_")) {
                cmd.env_remove(name);
            }
        }
        cmd.current_dir(&self.dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env(
                "GIT_CONFIG_GLOBAL",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            )
            .env("GIT_ALLOW_PROTOCOL", "https:ssh:file")
            .env(
                "GIT_SSH_COMMAND",
                "ssh -o BatchMode=yes -o StrictHostKeyChecking=yes",
            )
            .env("GIT_AUTHOR_NAME", "Sillok")
            .env("GIT_AUTHOR_EMAIL", "sillok@localhost")
            .env("GIT_COMMITTER_NAME", "Sillok")
            .env("GIT_COMMITTER_EMAIL", "sillok@localhost")
            .env("GIT_AUTHOR_DATE", "2000-01-01T00:00:00Z")
            .env("GIT_COMMITTER_DATE", "2000-01-01T00:00:00Z")
            .args([
                "--no-replace-objects",
                "-c",
                "core.hooksPath=disabled-hooks",
                "-c",
                "commit.gpgSign=false",
                "-c",
                "credential.interactive=false",
                "-c",
                "http.followRedirects=false",
                "-c",
                "gc.auto=0",
                "-c",
                "fetch.fsckObjects=true",
                "-c",
                "core.deltaBaseCacheLimit=4m",
                "-c",
                "pack.threads=1",
                "-c",
                "pack.windowMemory=4m",
                "-c",
                "core.packedGitLimit=16m",
                "-c",
                "core.packedGitWindowSize=1m",
            ])
            .args(args);
        cmd
    }

    /// Drain only the expected bounded stdout. Leave stderr redacted, even on remote errors.
    pub async fn run(&self, args: &[&str], input: &[u8], limit: usize) -> Result<Vec<u8>> {
        match timeout(Duration::from_secs(60), self.execute(args, input, limit)).await {
            Ok(result) => result,
            Err(_) => Err(Error::Git("git_timeout")),
        }
    }

    async fn execute(&self, args: &[&str], input: &[u8], limit: usize) -> Result<Vec<u8>> {
        let mut child = match self.command(args).spawn() {
            Ok(value) => value,
            Err(_) => return Err(Error::Git("git_unavailable")),
        };
        let (Some(mut pipe), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(Error::Git("git_pipe"));
        };
        let mut output = Vec::new();
        let write = async move {
            let status = pipe.write_all(input).await;
            drop(pipe);
            status
        };
        let mut reader = stdout.take(limit as u64 + 1);
        if tokio::try_join!(write, reader.read_to_end(&mut output)).is_err() {
            return Err(Error::Git("git_pipe"));
        }
        if output.len() > limit {
            return Err(Error::Integrity);
        }
        match child.wait().await {
            Ok(status) if status.success() => Ok(output),
            _ => Err(Error::Git("git_command")),
        }
    }

    /// Only object IDs and fixed-format Git output are parsed as text.
    pub async fn text(&self, args: &[&str], input: &[u8]) -> Result<String> {
        let bytes = match self.run(args, input, 8192).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match String::from_utf8(bytes) {
            Ok(text) => Ok(text.trim_end().to_owned()),
            Err(_) => Err(Error::Integrity),
        }
    }
}

fn private(path: PathBuf) -> Result<PathBuf> {
    let builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    match builder.create(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(_) => return Err(Error::Git("git_cache")),
    }
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(value) => value,
        Err(_) => return Err(Error::Git("git_cache")),
    };
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err(Error::Git("git_cache"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.mode() & 0o077 != 0 || meta.uid() != rustix::process::geteuid().as_raw() {
            return Err(Error::Git("git_cache"));
        }
    }
    Ok(path)
}
