//! The same service and TLS implementation as production on a random loopback port.

use crate::{Result, issuer, postgres::Cluster};
use sillok_link::{
    client::Relay,
    origin::Origin,
    tls::{self, Mode},
};
use sillok_relay::{
    database::{
        accounts,
        connect::{Pool, acquire},
    },
    routes::{quic, router},
    service::{context::Service, provider::Provider},
};
use std::{
    net::{Ipv4Addr, SocketAddr, TcpListener},
    path::PathBuf,
    sync::Arc,
};
use tokio::task::JoinSet;
use zeroize::Zeroizing;

pub struct Lab {
    pub relay: Relay,
    pub pem: String,
    pub cert: Vec<u8>,
    pub pool: Pool,
    pub cluster: Arc<Cluster>,
    pub services: JoinSet<Result<()>>,
}

impl Lab {
    /// Use fresh ephemeral certificates. Do not alter the OS trust store.
    pub async fn start(assets: Option<PathBuf>, blackhole: bool, mode: Mode) -> Result<Self> {
        let root = match tokio::task::spawn_blocking(Cluster::start).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let root = match root {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let cluster = Arc::new(root);
        let pool = match cluster.clone().database().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let socket = match TcpListener::bind((Ipv4Addr::LOCALHOST, 0)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match socket.set_nonblocking(true) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let addr = match socket.local_addr() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let origin = match Origin::parse(&format!("https://{addr}")) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        // WebTransport certificate hashes require a short-lived, non-RSA certificate.
        let today = jiff::tz::TimeZone::UTC
            .to_datetime(jiff::Timestamp::now())
            .date();
        let mut params =
            match rcgen::CertificateParams::new(vec!["127.0.0.1".into(), "localhost".into()]) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
        let yesterday = match today.yesterday() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let end = match today.checked_add(jiff::SignedDuration::from_hours(24 * 7)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let date = |value: jiff::civil::Date| {
            rcgen::date_time_ymd(
                i32::from(value.year()),
                value.month() as u8,
                value.day() as u8,
            )
        };
        params.not_before = date(yesterday);
        params.not_after = date(end);
        let secret_key = match rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let cert = match params.self_signed(&secret_key) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let pem = cert.pem();
        let key = Zeroizing::new(secret_key.serialize_pem());
        drop(secret_key);
        let server = match tls::server(mode, pem.as_bytes(), key.as_bytes()) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        drop(key);
        let tls = Arc::new(server);
        let relay = match Relay::new(origin.clone(), Mode::Strict, Some(pem.as_bytes())) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let http = match tls::http(Mode::Strict, Some(pem.as_bytes())) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let base = origin.as_str().to_owned();
        let secret = match sillok_wire::authorization::secret() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let provider = match Provider::new(
            format!("{base}{}", issuer::REALM),
            "sillok-lab".into(),
            Zeroizing::new(secret),
            "2".into(),
            &origin,
            http,
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let app = Service::shared(pool.clone(), origin, provider, None);
        let routes = router::build(app.clone(), assets).nest(issuer::REALM, issuer::routes(base));
        let config = axum_server::tls_rustls::RustlsConfig::from_config(tls.clone());
        let http = match axum_server::from_tcp(socket) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut services = JoinSet::new();
        services.spawn(async move {
            match http
                .acceptor(sillok_relay::service::run::accept_https(config))
                .first_request_timeout(std::time::Duration::from_secs(10))
                .serve(routes.into_make_service_with_connect_info::<SocketAddr>())
                .await
            {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            Ok(())
        });
        services.spawn(async move {
            if blackhole {
                // Binding without reading prevents the kernel from replying with ICMP port unreachable.
                let socket = match tokio::net::UdpSocket::bind(addr).await {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                std::future::pending::<()>().await;
                drop(socket);
                return Ok(());
            }
            match quic::serve(app, addr, tls).await {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            Ok(())
        });
        Ok(Self {
            relay,
            pem,
            cert: cert.der().to_vec(),
            pool,
            cluster,
            services,
        })
    }

    /// The first-account path is identical to the bootstrap command.
    pub async fn bootstrap(&self) -> Result<String> {
        let mut cx = match acquire(&self.pool).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let code = match accounts::issue(&mut cx, true, None).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(code)
    }

    /// Shut down network tasks before stopping the temporary database process.
    pub async fn shutdown(mut self) -> Result<()> {
        self.services.shutdown().await;
        drop(self.relay);
        drop(self.pool);
        match tokio::task::spawn_blocking(move || drop(self.cluster)).await {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }
}
