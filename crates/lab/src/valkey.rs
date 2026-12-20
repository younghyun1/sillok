//! Private Unix-only Valkey fixture with a random ACL, no persistent database and no TCP listener.
use crate::{Result, process::Running};
use std::{
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

pub struct Instance {
    process: Running,
    _directory: tempfile::TempDir,
    pub socket: PathBuf,
    pub password: Zeroizing<String>,
}

impl Instance {
    /// Only lab-generated data reaches this process. It cannot access an installed cache.
    pub fn start() -> Result<Self> {
        let directory = match tempfile::tempdir() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let socket = directory.path().join("cache.sock");
        let acl = directory.path().join("users.acl");
        let password = match sillok_wire::authorization::secret() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let password = Zeroizing::new(password);
        let config = Zeroizing::new(format!(
            "user default off\nuser sillok reset on >{} ~sillok:pages:v1:* -@all +getrange +set\n",
            password.as_str()
        ));
        match std::fs::write(&acl, config.as_bytes()) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        drop(config);
        let process = match Command::new("valkey-server")
            .current_dir(directory.path())
            .args([
                "--port",
                "0",
                "--save",
                "",
                "--appendonly",
                "no",
                "--maxmemory",
                "16mb",
                "--maxmemory-policy",
                "allkeys-lru",
                "--unixsocketperm",
                "700",
            ])
            .arg("--unixsocket")
            .arg(&socket)
            .arg("--aclfile")
            .arg(acl)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut instance = Self {
            process: Running(process),
            _directory: directory,
            socket,
            password,
        };
        let began = Instant::now();
        while began.elapsed() < Duration::from_secs(4) {
            let status = match instance.process.0.try_wait() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if status.is_some() {
                return Err(anyhow::anyhow!("private Valkey did not start"));
            }
            if std::os::unix::net::UnixStream::connect(&instance.socket).is_ok() {
                return Ok(instance);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Err(anyhow::anyhow!("private Valkey did not become ready"))
    }
}
