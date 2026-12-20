//! The same service and TLS implementation as production on a random loopback port.

use crate::{Result, postgres::Cluster};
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
    identity::gate::Gate,
    routes::{quic, router},
    service::context::Service,
};
use std::{
    net::{Ipv4Addr, SocketAddr, TcpListener},
    path::PathBuf,
    sync::Arc,
};
use tokio::task::JoinSet;
use zeroize::Zeroizing;

pub struct Lab {
    service: std::sync::Weak<Service>,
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
        Self::with_cache(assets, blackhole, mode, |_, _| {
            let cache = match sillok_relay::cache::policy::Cache::memory(
                16,
                std::time::Duration::from_secs(120),
            ) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            Ok(cache)
        })
        .await
    }

    /// Inject a storage policy without mutating the calling environment.
    pub async fn with_cache(
        assets: Option<PathBuf>,
        blackhole: bool,
        mode: Mode,
        cache: impl FnOnce(
            &sillok_relay::identity::secrets::Keys,
            &Origin,
        ) -> Result<sillok_relay::cache::policy::Cache>,
    ) -> Result<Self> {
        let root = match tokio::task::spawn_blocking(Cluster::start).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let root = match root {
            Ok(value) => value,
            Err(error) => return Err(error.context("initializing local PostgreSQL")),
        };
        let cluster = Arc::new(root);
        let pool = match cluster.clone().database().await {
            Ok(value) => value,
            Err(error) => return Err(error.context("applying the service schema")),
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
        let base = if assets.is_some() {
            format!("https://localhost:{}", addr.port())
        } else {
            format!("https://{addr}")
        };
        let origin = match Origin::parse(&base) {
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
        let secret = match sillok_wire::authorization::secret() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let gate = match Gate::new(&origin, &Zeroizing::new(secret)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match sillok_relay::database::binding::confirm(&pool, &gate.keys).await {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let cache = match cache(&gate.keys, &origin) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let app = Service::with_cache(pool.clone(), origin, gate, None, cache);
        let service = Arc::downgrade(&app);
        let routes = router::build(app.clone(), assets);
        let config = axum_server::tls_rustls::RustlsConfig::from_config(tls.clone());
        let http = match axum_server::from_tcp_rustls(socket, config) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut services = JoinSet::new();
        services.spawn(async move {
            match http
                .map(sillok_relay::service::run::no_delay)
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
            service,
            relay,
            pem,
            cert: cert.der().to_vec(),
            pool,
            cluster,
            services,
        })
    }

    /// Wait for the upload worker to take its permit while a test transaction holds the stream.
    #[cfg(unix)]
    pub(crate) fn verification_slots(&self) -> Result<usize> {
        match self.service.upgrade() {
            Some(app) => Ok(app.crypto.available_permits()),
            None => Err(anyhow::anyhow!("relay stopped during upload")),
        }
    }

    /// Counters are observed inside the test process without a public diagnostics endpoint.
    pub fn pages(&self) -> Result<sillok_relay::cache::policy::Counts> {
        match self.service.upgrade() {
            Some(app) => Ok(app.cache.counts()),
            None => Err(anyhow::anyhow!("relay stopped during measurement")),
        }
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
