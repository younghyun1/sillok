//! One TLS configuration and request policy for TCP, local sockets or both.
use super::limit::Peer;
use crate::error::{Error, Result};
use axum_server::{Control, Handle, tls_rustls::RustlsConfig};
use std::{
    env,
    net::{SocketAddr, TcpListener},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

/// An absent TCP endpoint also disables WebTransport, including in QUIC-enabled binaries.
pub struct Listeners {
    address: Option<SocketAddr>,
    #[cfg(unix)]
    socket: Option<PathBuf>,
}

impl Listeners {
    /// Missing or invalid endpoints never cause an implicit bind to a network interface.
    pub(super) fn load() -> Result<Self> {
        let tcp = match env::var("SILLOK_LISTEN") {
            Ok(value) if value == "off" => None,
            Ok(value) => match value.parse::<SocketAddr>() {
                Ok(value) => Some(value),
                Err(_) => return Err(Error::Config),
            },
            Err(env::VarError::NotPresent) => None,
            Err(_) => return Err(Error::Config),
        };
        let socket = env::var_os("SILLOK_LISTEN_SOCKET").map(PathBuf::from);
        Self::new(tcp, socket)
    }

    /// Keep the same origin, sign-in flow and certificate on every listener.
    pub fn new(address: Option<SocketAddr>, socket: Option<PathBuf>) -> Result<Self> {
        if address.is_none() && socket.is_none() {
            return Err(Error::Config);
        }
        if let Some(path) = &socket
            && (!cfg!(unix)
                || !path.is_absolute()
                || path.file_name().is_none()
                || path
                    .components()
                    .any(|c| c == std::path::Component::ParentDir))
        {
            return Err(Error::Config);
        }
        Ok(Self {
            address,
            #[cfg(unix)]
            socket,
        })
    }

    /// Bind every requested endpoint before accepting any connections.
    pub async fn bind(self) -> Result<Bound> {
        match tokio::task::spawn_blocking(move || self.open()).await {
            Ok(value) => value,
            Err(_) => Err(Error::Unavailable),
        }
    }

    fn open(self) -> Result<Bound> {
        let tcp = match self.address {
            Some(address) => {
                let listener = match TcpListener::bind(address) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                match listener.set_nonblocking(true) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                let actual = match listener.local_addr() {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                Some((listener, actual))
            }
            None => None,
        };
        #[cfg(unix)]
        let socket = match self.socket {
            Some(path) => {
                let local = match super::socket::Lease::bind(path) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Some(local)
            }
            None => None,
        };
        Ok(Bound {
            tcp,
            #[cfg(unix)]
            socket,
        })
    }
}

/// Owning both listeners prevents a failed bind from starting a partial service.
pub struct Bound {
    tcp: Option<(TcpListener, SocketAddr)>,
    #[cfg(unix)]
    socket: Option<(std::os::unix::net::UnixListener, super::socket::Lease)>,
}

impl Bound {
    /// WebTransport can only use an explicitly configured network port.
    pub fn address(&self) -> Option<SocketAddr> {
        self.tcp.as_ref().map(|(_, address)| *address)
    }

    /// Share one shutdown control so no listener can outlive the database lease.
    pub async fn serve(
        self,
        api: axum::Router,
        tls: Arc<rustls::ServerConfig>,
        control: Control,
    ) -> Result<()> {
        let config = RustlsConfig::from_config(tls);
        #[cfg(unix)]
        if let Some((listener, lease)) = self.socket {
            let socket = match axum_server::from_unix_rustls(listener, config.clone()) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            tracing::info!(tcp = self.tcp.is_some(), "Starting local TLS listener");
            let server = socket
                .handle(Handle::with_control(control.clone()))
                .first_request_timeout(Duration::from_secs(10))
                .serve(api.clone().into_make_service_with_connect_info::<Peer>());
            let result = match self.tcp {
                Some(address) => {
                    let tcp = network(address, api, config, control);
                    match tokio::try_join!(tcp, server) {
                        Ok(_) => Ok(()),
                        Err(error) => Err(error.into()),
                    }
                }
                None => match server.await {
                    Ok(()) => Ok(()),
                    Err(error) => Err(error.into()),
                },
            };
            if tokio::task::spawn_blocking(move || drop(lease))
                .await
                .is_err()
            {
                return Err(Error::Unavailable);
            }
            return result;
        }
        let Some(address) = self.tcp else {
            return Err(Error::Config);
        };
        match network(address, api, config, control).await {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }
}

/// TCP_NODELAY only applies to the network listener.
async fn network(
    (listener, address): (TcpListener, SocketAddr),
    api: axum::Router,
    config: RustlsConfig,
    control: Control,
) -> std::io::Result<()> {
    tracing::info!(listen = %address, "Starting network TLS listener");
    let server = match axum_server::from_tcp_rustls(listener, config) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    server
        .map(super::run::no_delay)
        .handle(Handle::with_control(control))
        .first_request_timeout(Duration::from_secs(10))
        .serve(api.into_make_service_with_connect_info::<Peer>())
        .await
}
