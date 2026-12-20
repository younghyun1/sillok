//! A private Valkey fixture. TCP is loopback-only, ephemeral and requires TLS 1.3.
use crate::{Result, process::Running};
use anyhow::Context;
use sillok_link::tls::Mode;
use sillok_relay::cache::valkey::Endpoint;
use std::{
    net::{Ipv4Addr, TcpListener},
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

/// The negative control uses an unrelated, valid trust anchor.
#[derive(clap::ValueEnum, Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Channel {
    #[default]
    Socket,
    Tls,
    Untrusted,
}

/// Keep the original port, key and ACL while the database process is stopped.
pub struct Instance {
    process: Option<Running>,
    directory: tempfile::TempDir,
    tls: Option<(u16, String)>,
    password: Zeroizing<String>,
}

/// Generate disposable credentials in an owner-only directory. No persistent trust store changes.
fn loopback(path: &Path, channel: Channel) -> Result<(u16, String)> {
    let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, 0)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let address = match listener.local_addr() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let signed = match rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let key = Zeroizing::new(signed.signing_key.serialize_pem());
    let pem = signed.cert.pem();
    match std::fs::write(path.join("server.pem"), pem.as_bytes()) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match std::fs::write(path.join("key.pem"), key.as_bytes()) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    drop(key);
    let root = if channel == Channel::Untrusted {
        let other = match rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        other.cert.pem()
    } else {
        pem
    };
    Ok((address.port(), root))
}

impl Instance {
    /// Run process startup and filesystem setup outside the async worker pool.
    pub async fn isolated(channel: Channel) -> Result<Self> {
        let started = match tokio::task::spawn_blocking(move || Self::start(channel)).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        started.context("starting isolated Valkey")
    }
    /// The cache can never use an installed database or persistent credentials.
    fn start(channel: Channel) -> Result<Self> {
        let directory = match tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let password = match sillok_wire::authorization::secret() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let password = Zeroizing::new(password);
        let config = Zeroizing::new(format!(
            "user default off\nuser sillok reset on >{} ~sillok:pages:v1:* -@all +getrange +set\n",
            password.as_str()
        ));
        match std::fs::write(directory.path().join("users.acl"), config.as_bytes()) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        drop(config);
        let tls = match channel {
            Channel::Socket => None,
            Channel::Tls | Channel::Untrusted => {
                let config = match loopback(directory.path(), channel) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Some(config)
            }
        };
        let mut instance = Self {
            process: None,
            directory,
            tls,
            password,
        };
        match instance.launch() {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(instance)
    }

    /// Hand the relay the sole copy of the ACL password held by this fixture.
    pub fn endpoint(&mut self) -> Result<Endpoint> {
        let user = String::from("sillok");
        let password = std::mem::take(&mut self.password);
        let configured = match &self.tls {
            Some((port, ca)) => Endpoint::tls(
                "127.0.0.1".into(),
                *port,
                Mode::Strict,
                Some(ca.as_bytes()),
                user,
                password,
            ),
            None => Endpoint::unix(self.directory.path().join("cache.sock"), user, password),
        };
        match configured {
            Ok(endpoint) => Ok(endpoint),
            Err(error) => Err(error.into()),
        }
    }

    /// Reap the process before measuring the first request with an unavailable cache.
    pub fn stop(&mut self) {
        drop(self.process.take());
    }

    /// Unix readiness also works for a TLS fixture. No unauthenticated TCP probe is needed.
    pub fn launch(&mut self) -> Result<()> {
        if self.process.is_some() {
            return Err(anyhow::anyhow!("fixture already running"));
        }
        let path = self.directory.path();
        let socket = path.join("cache.sock");
        let mut command = Command::new("valkey-server");
        command
            .current_dir(path)
            .args([
                "--bind",
                "127.0.0.1",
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
            .arg(path.join("users.acl"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some((port, _)) = &self.tls {
            command
                .arg("--tls-port")
                .arg(port.to_string())
                .args(["--tls-protocols", "TLSv1.3", "--tls-auth-clients", "no"])
                .arg("--tls-key-file")
                .arg(path.join("key.pem"))
                .arg("--tls-cert-file")
                .arg(path.join("server.pem"));
        }
        let process = match command.spawn() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut child = Running(process);
        let began = Instant::now();
        while began.elapsed() < Duration::from_secs(4) {
            let status = match child.0.try_wait() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if status.is_some() {
                return Err(anyhow::anyhow!("private Valkey did not start"));
            }
            if UnixStream::connect(&socket).is_ok() {
                self.process = Some(child);
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Err(anyhow::anyhow!("private Valkey did not become ready"))
    }
}
