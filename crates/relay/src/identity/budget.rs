//! Constant-space authentication limits. Never allocate state for arbitrary user names or addresses.
use crate::error::{Error, Result};
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use std::{
    hash::{BuildHasher, Hash, RandomState},
    net::IpAddr,
    num::NonZeroU32,
    sync::Arc,
};
use tokio::sync::Semaphore;

struct Buckets {
    key: RandomState,
    limits: Box<[DefaultDirectRateLimiter]>,
}

impl Buckets {
    /// Independent secret hash seeds make collisions unpredictable. A collision shares one budget.
    fn new(count: usize, per_minute: u32) -> Result<Self> {
        let size = match NonZeroU32::new(per_minute) {
            Some(size) => size,
            None => return Err(Error::Config),
        };
        let quota = Quota::per_minute(size);
        let limits = (0..count).map(|_| RateLimiter::direct(quota)).collect();
        Ok(Self {
            key: RandomState::new(),
            limits,
        })
    }

    /// Reject without queuing any work on exhaustion.
    fn check(&self, value: impl Hash) -> Result<()> {
        let index = (self.key.hash_one(value) % self.limits.len() as u64) as usize;
        match self.limits[index].check() {
            Ok(()) => Ok(()),
            Err(_) => Err(Error::Busy),
        }
    }
}

/// Rate limits bound work over time. Permits independently bound instantaneous memory use.
pub struct Budget {
    sources: Buckets,
    users: Buckets,
    attempts: Buckets,
    pub(super) hashing: Arc<Semaphore>,
}

impl Budget {
    /// Two password workers can hold 64 MiB of scratch memory at peak.
    pub fn new() -> Result<Self> {
        let sources = match Buckets::new(256, 60) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let users = match Buckets::new(1024, 8) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let attempts = match Buckets::new(256, 24) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self {
            sources,
            users,
            attempts,
            hashing: Arc::new(Semaphore::new(2)),
        })
    }

    /// Treat an IPv6 /64 as a source so interface privacy addresses share limits.
    pub fn source(&self, ip: IpAddr, expensive: bool) -> Result<()> {
        let network = match ip.to_canonical() {
            IpAddr::V4(v4) => u128::from(v4.to_bits()),
            IpAddr::V6(v6) => v6.to_bits() & (u128::MAX << 64),
        };
        match self.sources.check(network) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if expensive {
            return self.attempts.check(network);
        }
        Ok(())
    }

    /// A distributed set of addresses still draws from the same account budget.
    pub fn user(&self, subject: &[u8; 32]) -> Result<()> {
        self.users.check(subject)
    }
}
