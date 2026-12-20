//! Runtime storage selection. PostgreSQL always controls the durable log and visibility.
use super::memory::Memory;
use crate::{
    error::{Error, Result},
    repository::changes::{PageCache, PageKey, Probe},
};
use bytes::Bytes;
use std::{
    sync::atomic::{AtomicU64, Ordering::Relaxed},
    time::Duration,
};

/// Content-free cumulative counters, available locally for measurements.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Counts {
    pub memory_hits: u64,
    pub valkey_hits: u64,
    pub valkey_writes: u64,
    pub loads: u64,
    pub bypasses: u64,
    pub failures: u64,
}

/// The server can read directly from PostgreSQL, or consult memory, Valkey, or both.
#[derive(Default)]
pub struct Cache {
    memory: Option<Memory>,
    #[cfg(feature = "valkey")]
    shared: Option<super::valkey::Shared>,
    hits: AtomicU64,
    remote: AtomicU64,
    writes: AtomicU64,
    loads: AtomicU64,
    bypasses: AtomicU64,
    failures: AtomicU64,
}

impl Cache {
    /// A bad bound is a configuration error. Zero would make entries immediately unusable.
    pub fn memory(mib: usize, ttl: Duration) -> Result<Self> {
        if !(1..=256).contains(&mib) || !(1..=3600).contains(&ttl.as_secs()) {
            return Err(Error::Config);
        }
        Ok(Self {
            memory: Some(Memory::new(mib * 1024 * 1024, ttl)),
            ..Self::default()
        })
    }

    /// Configure an optional second level. With no local budget every lookup goes to Valkey.
    #[cfg(feature = "valkey")]
    pub fn with_valkey(mut self, shared: super::valkey::Shared) -> Self {
        self.shared = Some(shared);
        self
    }

    /// A snapshot is diagnostic only. No counter participates in correctness.
    pub fn counts(&self) -> Counts {
        Counts {
            memory_hits: self.hits.load(Relaxed),
            valkey_hits: self.remote.load(Relaxed),
            valkey_writes: self.writes.load(Relaxed),
            loads: self.loads.load(Relaxed),
            bypasses: self.bypasses.load(Relaxed),
            failures: self.failures.load(Relaxed),
        }
    }

    /// Runtime choices contain no caller-provided identifiers.
    pub fn name(&self) -> &'static str {
        #[cfg(feature = "valkey")]
        if self.shared.is_some() {
            return if self.memory.is_some() {
                "tiered"
            } else {
                "valkey"
            };
        }
        if self.memory.is_some() {
            "memory"
        } else {
            "postgres"
        }
    }
}

impl PageCache for Cache {
    fn probe(&self, key: PageKey) -> Probe {
        if let Some(memory) = &self.memory
            && let Some(body) = memory.get(key)
        {
            self.hits.fetch_add(1, Relaxed);
            return Probe::Hit(body);
        }
        #[cfg(feature = "valkey")]
        if let Some(shared) = &self.shared {
            if shared.available() {
                return Probe::Remote;
            }
            self.bypasses.fetch_add(1, Relaxed);
        }
        Probe::Load
    }
    async fn fetch(&self, key: PageKey) -> Option<Bytes> {
        #[cfg(feature = "valkey")]
        if let Some(shared) = &self.shared {
            match shared.get(key).await {
                Ok(Some(body)) => {
                    self.remote.fetch_add(1, Relaxed);
                    if let Some(memory) = &self.memory {
                        memory.put(key, &body);
                    }
                    return Some(body);
                }
                Err(Error::Busy) => {
                    self.bypasses.fetch_add(1, Relaxed);
                }
                Err(_) => {
                    self.failures.fetch_add(1, Relaxed);
                }
                Ok(None) => {}
            }
        }
        #[cfg(not(feature = "valkey"))]
        let _ = key;
        None
    }
    async fn store(&self, key: PageKey, body: &Bytes) {
        self.loads.fetch_add(1, Relaxed);
        if let Some(memory) = &self.memory {
            memory.put(key, body);
        }
        #[cfg(feature = "valkey")]
        if let Some(shared) = &self.shared
            && shared.available()
        {
            match shared.put(key, body).await {
                Ok(()) => self.writes.fetch_add(1, Relaxed),
                Err(Error::Busy) => self.bypasses.fetch_add(1, Relaxed),
                Err(_) => self.failures.fetch_add(1, Relaxed),
            };
        }
    }
}
