//! Isolated Unix-only test cluster. No environment DSN, home folder or TCP listener is used.

use crate::Result;
use sillok_relay::database::connect::{Channel, Database, Pool};
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use tempfile::TempDir;
use zeroize::Zeroizing;

/// Destroy a cluster only after its own postmaster exits.
pub struct Cluster {
    dir: TempDir,
    data: PathBuf,
}

impl Cluster {
    /// A fresh random 0700 directory contains the server, socket, log and every local test profile.
    pub fn start() -> Result<Self> {
        let dir = match crate::isolated::workspace()
            .prefix("sillok-lab-")
            .tempdir_in("/tmp")
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let data = dir.path().join("pg");
        let mut init = command("initdb");
        init.args([
            "-U",
            "sillok_bootstrap",
            "--auth-local=trust",
            "--auth-host=reject",
            "--encoding=UTF8",
            "--locale=C",
            "-D",
        ])
        .arg(&data);
        match success(init) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let cluster = match Self::launch(dir, data) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match cluster.exec("sillok_bootstrap", "postgres", "CREATE DATABASE sillok;") {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match cluster.exec(
            "sillok_bootstrap",
            "sillok",
            include_str!("../../../deployment/postgresql/roles.sql"),
        ) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(cluster)
    }

    /// Fork only the throwaway lab server. Verify the physical backup before starting its own socket.
    pub async fn backup(self: std::sync::Arc<Self>) -> Result<Self> {
        let work = tokio::task::spawn_blocking(move || {
            let dir = match crate::isolated::workspace()
                .prefix("sillok-restore-")
                .tempdir_in("/tmp")
            {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let data = dir.path().join("pg");
            let mut backup = command("pg_basebackup");
            backup
                .args(["-U", "sillok_bootstrap", "-w", "-h"])
                .arg(self.path())
                .args(["-c", "fast", "-X", "stream", "-D"])
                .arg(&data);
            match success(backup) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            let mut verify = command("pg_verifybackup");
            verify.arg(&data);
            match success(verify) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            let restored = match Self::launch(dir, data) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            // The disposable postmaster trusts only clients inside its private temporary directory.
            match restored.exec("sillok_bootstrap", "sillok", concat!(
                include_str!("../../../deployment/postgresql/recovery.sql"),
                "ALTER ROLE sillok_recovery LOGIN;",
                "DO $check$ BEGIN IF NOT EXISTS (SELECT FROM backup_code) THEN RAISE EXCEPTION 'missing code fixture'; END IF; END $check$;",
            )) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            Ok(restored)
        });
        match work.await {
            Ok(value) => value,
            Err(error) => Err(error.into()),
        }
    }

    /// Verify one-use material is gone before revoking the temporary role.
    pub async fn retire_recovery(self: std::sync::Arc<Self>) -> Result<()> {
        let work = tokio::task::spawn_blocking(move || {
            self.exec("sillok_bootstrap", "sillok", concat!(
                "DO $check$ BEGIN IF EXISTS (SELECT FROM backup_code) OR EXISTS (SELECT FROM login WHERE login_revoked IS NULL) ",
                "OR EXISTS (SELECT FROM enrollment WHERE enrollment_used IS NULL) OR EXISTS (SELECT FROM challenge) ",
                "OR EXISTS (SELECT FROM endpoint) OR EXISTS (SELECT FROM ack) ",
                "THEN RAISE EXCEPTION 'stale state after restore'; END IF; END $check$;",
                include_str!("../../../deployment/postgresql/recovery-end.sql"),
            ))
        });
        match work.await {
            Ok(value) => value,
            Err(error) => Err(error.into()),
        }
    }

    /// Separate socket directories allow the two clusters to run with no network listeners.
    fn launch(dir: TempDir, data: PathBuf) -> Result<Self> {
        let mut server = command("pg_ctl");
        server
            .arg("-D")
            .arg(&data)
            .arg("-l")
            .arg(dir.path().join("server.log"))
            .args(["-w", "-o"])
            .arg(format!(
                "-h '' -k {} -c unix_socket_permissions=0700 -c shared_buffers=32MB -c max_connections=24",
                dir.path().display()
            ))
            .arg("start");
        match success(server) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }

        Ok(Self { dir, data })
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    /// Apply the same migrations and least-privilege role grants used by deployment.
    pub async fn database(self: std::sync::Arc<Self>) -> Result<Pool> {
        let migrator = self.connect("sillok_migrator");
        let count = match migrator.migrate().await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if count < 4 {
            return Err(anyhow::anyhow!("relay migrations were not embedded"));
        }
        let grant = self.clone();
        let result = match tokio::task::spawn_blocking(move || {
            grant.exec(
                "sillok_migrator",
                "sillok",
                include_str!("../../../deployment/postgresql/grants.sql"),
            )
        })
        .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match result {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let pool = match self.connect("sillok_runtime").pool().await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(pool)
    }

    pub(crate) fn connect(&self, role: &str) -> Database {
        Database {
            dsn: Zeroizing::new(format!(
                "host={} user={role} dbname=sillok",
                self.dir.path().display()
            )),
            channel: Channel::Unix,
        }
    }

    pub(crate) fn exec(&self, user: &str, database: &str, script: &str) -> Result<()> {
        let mut psql = command("psql");
        psql.args(["-X", "-q", "-w", "-v", "ON_ERROR_STOP=1", "-U", user, "-h"])
            .arg(self.dir.path())
            .args(["-d", database])
            .stdin(Stdio::piped());
        let mut process = match psql.spawn() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let Some(mut input) = process.stdin.take() else {
            return Err(anyhow::anyhow!("psql stdin unavailable"));
        };
        let written = input.write_all(script.as_bytes());
        drop(input);
        let status = match process.wait() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match written {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        if !status.success() {
            return Err(anyhow::anyhow!("PostgreSQL provisioning failed"));
        }
        Ok(())
    }
}

impl Drop for Cluster {
    fn drop(&mut self) {
        let mut stop = command("pg_ctl");
        stop.arg("-D")
            .arg(&self.data)
            .args(["-m", "fast", "-w", "stop"]);
        if let Err(error) = success(stop) {
            tracing::error!(error=%error,"Test postmaster did not stop cleanly");
            self.dir.disable_cleanup(true);
        }
    }
}

/// Ensure psql, pg_ctl and initdb cannot consume connection options from PG* or startup files.
pub(crate) fn command(binary: &str) -> Command {
    let mut command = Command::new(binary);
    for (key, _) in std::env::vars_os() {
        if key.as_encoded_bytes().starts_with(b"PG") {
            command.env_remove(key);
        }
    }
    command.stdin(Stdio::null()).stdout(Stdio::null());
    command
}

pub(crate) fn success(mut cmd: Command) -> Result<()> {
    let status = match cmd.status() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !status.success() {
        return Err(anyhow::anyhow!(
            "{} failed",
            cmd.get_program().to_string_lossy()
        ));
    }
    Ok(())
}
