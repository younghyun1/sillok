//! One authenticated, multiplexed Valkey connection. TCP always uses the relay's Rustls policy.
use crate::{
    error::{Error, Result},
    service::{caching::number, config},
};
use redis::{AsyncConnectionConfig, RedisConnectionInfo, aio::MultiplexedConnection};
use rustls::pki_types::ServerName;
use sillok_link::tls;
use std::{env, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
    task::JoinHandle,
};
use tokio_rustls::TlsConnector;
use zeroize::Zeroizing;

pub(super) struct Connection {
    pub(super) client: MultiplexedConnection,
    driver: JoinHandle<()>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.driver.abort();
    }
}

/// Credential material is kept outside URLs. Unix deployments can use a private shared socket.
pub struct Endpoint {
    channel: Channel,
    user: String,
    password: Zeroizing<String>,
}

enum Channel {
    #[cfg(unix)]
    Unix(std::path::PathBuf),
    Tls {
        host: String,
        port: u16,
        name: ServerName<'static>,
        connector: TlsConnector,
    },
}

impl Endpoint {
    /// Never accept an implicit loopback address or a cleartext TCP endpoint.
    pub(super) fn load() -> Result<Self> {
        let password = match config::secret("SILLOK_VALKEY_PASSWORD_FILE") {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let user = match env::var("SILLOK_VALKEY_USER") {
            Ok(user) => user,
            Err(env::VarError::NotPresent) => "sillok".into(),
            _ => return Err(Error::Config),
        };
        match env::var_os("SILLOK_VALKEY_SOCKET") {
            #[cfg(unix)]
            Some(path) if env::var_os("SILLOK_VALKEY_HOST").is_none() => {
                Self::unix(path.into(), user, password)
            }
            Some(_) => Err(Error::Config),
            None => {
                let host = match config::value("SILLOK_VALKEY_HOST") {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                let port = match number("SILLOK_VALKEY_PORT", 6379, 1, 65535) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                let mode = match config::mode("SILLOK_VALKEY_TLS") {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                let ca = match config::ca("SILLOK_VALKEY_CA") {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Self::tls(host, port as u16, mode, ca.as_deref(), user, password)
            }
        }
    }

    /// Open only a verified TLS 1.3 channel. Private trust replaces the public roots.
    pub fn tls(
        host: String,
        port: u16,
        mode: tls::Mode,
        ca: Option<&[u8]>,
        user: String,
        password: Zeroizing<String>,
    ) -> Result<Self> {
        if port == 0 {
            return Err(Error::Config);
        }
        let name = match ServerName::try_from(host.clone()) {
            Ok(name) => name,
            Err(_) => return Err(Error::Config),
        };
        let tls = match tls::client(mode, ca) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Self::new(
            Channel::Tls {
                host,
                port,
                name,
                connector: TlsConnector::from(Arc::new(tls)),
            },
            user,
            password,
        )
    }

    /// Private sockets require an absolute path and the same ACL as remote deployments.
    #[cfg(unix)]
    pub fn unix(
        path: std::path::PathBuf,
        user: String,
        password: Zeroizing<String>,
    ) -> Result<Self> {
        if !path.is_absolute() {
            return Err(Error::Config);
        }
        Self::new(Channel::Unix(path), user, password)
    }

    /// Accept only nonempty identifiers. The password file is read once during startup.
    fn new(channel: Channel, user: String, password: Zeroizing<String>) -> Result<Self> {
        if user.is_empty()
            || user.len() > 128
            || user.chars().any(char::is_whitespace)
            || password.is_empty()
            || password.len() > 4096
        {
            return Err(Error::Config);
        }
        Ok(Self {
            channel,
            user,
            password,
        })
    }

    /// The outer deadline includes connecting, negotiating TLS and authenticating.
    pub(super) async fn connect(&self, deadline: Duration) -> Result<Connection> {
        match &self.channel {
            #[cfg(unix)]
            Channel::Unix(path) => {
                let stream = match tokio::net::UnixStream::connect(path).await {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                self.start(stream, deadline).await
            }
            Channel::Tls {
                host,
                port,
                name,
                connector,
            } => {
                let tcp = match TcpStream::connect((host.as_str(), *port)).await {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                match tcp.set_nodelay(true) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                let stream = match connector.connect(name.clone(), tcp).await {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                self.start(stream, deadline).await
            }
        }
    }

    /// Only AUTH, GETRANGE and SET are required. Never log a driver's error or connection details.
    async fn start(
        &self,
        stream: impl AsyncRead + AsyncWrite + Send + Unpin + 'static,
        deadline: Duration,
    ) -> Result<Connection> {
        let info = RedisConnectionInfo::default()
            .set_skip_set_lib_name()
            .set_username(&self.user)
            .set_password(self.password.as_str());
        let limits = AsyncConnectionConfig::new()
            .set_pipeline_buffer_size(16)
            .set_concurrency_limit(16)
            .set_response_timeout(Some(deadline));
        let (client, driver) =
            match MultiplexedConnection::new_with_config(&info, stream, limits).await {
                Ok(value) => value,
                Err(_) => return Err(Error::Unavailable),
            };
        drop(info);
        Ok(Connection {
            client,
            driver: tokio::spawn(driver),
        })
    }
}
