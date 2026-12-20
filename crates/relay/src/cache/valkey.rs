//! Optional Valkey read cache. A failed connection only affects the hit rate.
use super::{
    packet::{LIMIT, Protection},
    transport::{Connection, Endpoint},
};
use crate::{
    error::{Error, Result},
    identity::secrets::Keys,
    repository::changes::PageKey,
    service::caching::number,
};
use bytes::Bytes;
use redis::{Cmd, Value};
use sillok_link::origin::Origin;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    sync::{Mutex, Semaphore},
    time::timeout,
};

enum State {
    Cold,
    Live(Arc<Connection>),
    Retry(Instant),
}

/// Connection establishment is serialized. All live requests share a bounded multiplexed driver.
pub struct Shared {
    endpoint: Endpoint,
    state: Mutex<State>,
    protection: Arc<Protection>,
    workers: Arc<Semaphore>,
    deadline: Duration,
    ttl: u64,
}

impl Shared {
    /// File reads and TLS policy selection run at startup. The connection is opened on first use.
    pub(crate) fn load(keys: &Keys, origin: &Origin, ttl: Duration) -> Result<Self> {
        let endpoint = match Endpoint::load() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let ms = match number("SILLOK_VALKEY_TIMEOUT_MS", 25, 1, 1000) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Self::new(
            endpoint,
            keys,
            origin,
            ttl,
            Duration::from_millis(ms as u64),
        )
    }

    /// Explicit endpoint for isolated fixtures and embedders. No environment variables are read.
    #[cfg(unix)]
    pub fn unix(
        path: std::path::PathBuf,
        user: String,
        password: zeroize::Zeroizing<String>,
        keys: &Keys,
        origin: &Origin,
        ttl: Duration,
    ) -> Result<Self> {
        let endpoint = match Endpoint::unix(path, user, password) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Self::new(endpoint, keys, origin, ttl, Duration::from_millis(25))
    }

    /// Limit outstanding cache work independently of request admission and database capacity.
    fn new(
        endpoint: Endpoint,
        keys: &Keys,
        origin: &Origin,
        ttl: Duration,
        deadline: Duration,
    ) -> Result<Self> {
        if !(1..=3600).contains(&ttl.as_secs()) {
            return Err(Error::Config);
        }
        let protection = match Protection::new(keys, origin) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self {
            endpoint,
            state: Mutex::new(State::Cold),
            protection: Arc::new(protection),
            workers: Arc::new(Semaphore::new(8)),
            deadline,
            ttl: ttl.as_secs(),
        })
    }

    /// No polling or reconnection timer. The next read after the cooldown may reopen the channel.
    pub(super) fn available(&self) -> bool {
        if self.workers.available_permits() == 0 {
            return false;
        }
        match self.state.try_lock() {
            Ok(state) => !matches!(*state,State::Retry(until) if Instant::now()<until),
            Err(_) => false,
        }
    }

    /// Restrict logging to one event per failed connection, independent of request concurrency.
    fn suspend(state: &mut State) {
        *state = State::Retry(Instant::now() + Duration::from_secs(2));
        tracing::warn!(
            provider = "valkey",
            retryable = true,
            "Using authoritative storage while the page cache is unavailable"
        );
    }

    /// Other callers bypass a handshake immediately. Never wait for Valkey with a database lease.
    async fn connection(&self) -> Result<Arc<Connection>> {
        let mut state = match self.state.try_lock() {
            Ok(guard) => guard,
            Err(_) => return Err(Error::Busy),
        };
        match &*state {
            State::Live(link) => return Ok(Arc::clone(link)),
            State::Retry(until) if Instant::now() < *until => return Err(Error::Busy),
            _ => {}
        }
        match timeout(
            Duration::from_millis(250),
            self.endpoint.connect(self.deadline),
        )
        .await
        {
            Ok(Ok(connection)) => {
                let link = Arc::new(connection);
                *state = State::Live(Arc::clone(&link));
                Ok(link)
            }
            _ => {
                Self::suspend(&mut state);
                Err(Error::Unavailable)
            }
        }
    }

    /// A stale timeout must never retire a newer connection.
    async fn command(&self, cmd: &mut Cmd) -> Result<Value> {
        let link = match self.connection().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut client = link.client.clone();
        match timeout(self.deadline, cmd.query_async::<Value>(&mut client)).await {
            Ok(Ok(value)) => Ok(value),
            _ => {
                if let Ok(mut state) = self.state.try_lock()
                    && matches!(&*state,State::Live(current) if Arc::ptr_eq(current,&link))
                {
                    Self::suspend(&mut state);
                }
                Err(Error::Unavailable)
            }
        }
    }

    /// Fetch at most one byte beyond the largest permitted frame to detect a truncated value.
    pub(super) async fn get(&self, key: PageKey) -> Result<Option<Bytes>> {
        let permit = match Arc::clone(&self.workers).try_acquire_owned() {
            Ok(permit) => permit,
            Err(_) => return Err(Error::Busy),
        };
        let address = self.protection.address(key);
        let value = match self
            .command(redis::cmd("GETRANGE").arg(&address.name).arg(0).arg(LIMIT))
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let raw = match value {
            Value::BulkString(raw) => raw,
            _ => return Err(Error::Invalid),
        };
        if raw.is_empty() {
            return Ok(None);
        }
        let protection = Arc::clone(&self.protection);
        match tokio::task::spawn_blocking(move || {
            let _permit = permit;
            protection.open(&address, raw)
        })
        .await
        {
            Ok(value) => value,
            Err(_) => Err(Error::Unavailable),
        }
    }

    /// SET with EX publishes the value and its retention in one atomic operation.
    pub(super) async fn put(&self, key: PageKey, body: &Bytes) -> Result<()> {
        let permit = match Arc::clone(&self.workers).try_acquire_owned() {
            Ok(permit) => permit,
            Err(_) => return Err(Error::Busy),
        };
        let protection = Arc::clone(&self.protection);
        let body = body.clone();
        let (name, raw, _permit) = match tokio::task::spawn_blocking(move || {
            let address = protection.address(key);
            let sealed = protection.seal(&address, &body);
            (address.name, sealed, permit)
        })
        .await
        {
            Ok(value) => value,
            Err(_) => return Err(Error::Unavailable),
        };
        let raw = match raw {
            Ok(raw) => raw,
            Err(error) => return Err(error),
        };
        let response = match self
            .command(redis::cmd("SET").arg(name).arg(raw).arg("EX").arg(self.ttl))
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match response {
            Value::Okay => Ok(()),
            _ => Err(Error::Invalid),
        }
    }
}
