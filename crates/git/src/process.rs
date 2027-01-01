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

/// Check the portable subset of Git branch names used by all native clients.
pub fn valid_branch(name: &str) -> bool {
    name.len() <= 240
        && !matches!(name, "" | "HEAD" | "@")
        && !name.starts_with('-')
        && !name.starts_with("refs/")
        && !name.contains("..")
        && !name.ends_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
        && name
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock"))
}

/// The cache may contain ciphertext only. Refuse symbolic links and permissive existing directories.
pub struct Repo {
    pub dir: PathBuf,
    reference: String,
    ssh: Option<(PathBuf, PathBuf)>,
    deadline: Duration,
}

impl Repo {
    pub async fn create(dir: &Path) -> Result<Self> {
        let path = dir.to_path_buf();
        let dir = match tokio::task::spawn_blocking(move || private(path)).await {
            Ok(Ok(value)) => value,
            Ok(Err(error)) => return Err(error),
            Err(_) => return Err(Error::Locked),
        };
        Ok(Self {
            dir,
            reference: String::from("refs/heads/main"),
            ssh: None,
            deadline: Duration::from_secs(60),
        })
    }

    /// Only short branch names are accepted. Ref names must be literal in both
    /// ls-remote patterns and push refspecs, including the expected-old-value lease.
    pub fn select_branch(&mut self, name: &str) -> Result<()> {
        if !valid_branch(name) {
            return Err(Error::Git("git_branch"));
        }
        self.reference = format!("refs/heads/{name}");
        Ok(())
    }

    /// Fully qualified destination shared by discovery, publication and recovery.
    pub fn reference(&self) -> &str {
        &self.reference
    }

    /// A backup publisher can use a single deploy key even under a login with an SSH agent.
    /// Pass file names as data. Neither path becomes part of a shell program.
    pub fn deploy_key(&mut self, key: PathBuf, hosts: PathBuf) {
        self.ssh = Some((key, hosts));
    }

    /// Larger independent snapshots may need more than a single mirror page's transfer budget.
    pub fn deadline(&mut self, duration: Duration) {
        self.deadline = duration.min(Duration::from_secs(600));
    }

    /// Environment-supplied repository selectors must not redirect object or reference writes.
    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new("git");
        for (name, _) in std::env::vars_os() {
            if name.to_str().is_some_and(|v| v.starts_with("GIT_")) {
                cmd.env_remove(name);
            }
        }
        if let Some((key, hosts)) = &self.ssh {
            cmd.env("SILLOK_GIT_KEY", key)
                .env("SILLOK_GIT_HOSTS", hosts)
                .env("GIT_SSH_VARIANT", "ssh")
                .env("GIT_SSH_COMMAND", concat!(
                    "ssh -F /dev/null -o BatchMode=yes -o StrictHostKeyChecking=yes ",
                    "-o IdentitiesOnly=yes -o IdentityAgent=none -o ForwardAgent=no ",
                    "-o GlobalKnownHostsFile=/dev/null -o UserKnownHostsFile=\"$SILLOK_GIT_HOSTS\" ",
                    "-i \"$SILLOK_GIT_KEY\""
                ));
        } else {
            cmd.env(
                "GIT_SSH_COMMAND",
                "ssh -o BatchMode=yes -o StrictHostKeyChecking=yes",
            );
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
            .env("GIT_AUTHOR_NAME", "Sillok")
            .env("GIT_AUTHOR_EMAIL", "sillok@localhost")
            .env("GIT_COMMITTER_NAME", "Sillok")
            .env("GIT_COMMITTER_EMAIL", "sillok@localhost")
            .env("GIT_AUTHOR_DATE", "2000-01-01T00:00:00Z")
            .env("GIT_COMMITTER_DATE", "2000-01-01T00:00:00Z")
            .args([
                "--no-replace-objects",
                "-c",
                if cfg!(windows) {
                    "core.hooksPath=NUL"
                } else {
                    "core.hooksPath=/dev/null"
                },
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
        match timeout(self.deadline, self.execute(args, input, limit)).await {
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
