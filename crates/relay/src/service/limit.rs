//! A fixed amount of rate-limit state, independent of client-supplied keys.

use std::{
    hash::{BuildHasher, Hash, RandomState},
    net::{IpAddr, SocketAddr},
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

/// Only the accepting listener supplies this identity. All local socket callers share one budget.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum Peer {
    Network(IpAddr),
    #[cfg(unix)]
    Unix,
}

impl axum::extract::connect_info::Connected<SocketAddr> for Peer {
    fn connect_info(peer: SocketAddr) -> Self {
        Self::Network(peer.ip().to_canonical())
    }
}

#[cfg(unix)]
impl axum::extract::connect_info::Connected<std::os::unix::net::SocketAddr> for Peer {
    fn connect_info(_: std::os::unix::net::SocketAddr) -> Self {
        Self::Unix
    }
}

impl Peer {
    /// Treat an IPv6 /64 as a single source for password and account budgets.
    pub(crate) fn network(self) -> Self {
        match self {
            Self::Network(IpAddr::V6(v6)) => Self::Network(IpAddr::V6(
                std::net::Ipv6Addr::from_bits(v6.to_bits() & (u128::MAX << 64)),
            )),
            other => other,
        }
    }
}

/// Hashed windows deliberately share capacity on collision. A new address never allocates a cache entry.
pub struct Limits {
    buckets: Box<[AtomicU64]>,
    key: RandomState,
    start: Instant,
}

impl Limits {
    /// A fixed per-process allocation is sufficient for a small self-hosted instance.
    pub fn new() -> Self {
        let buckets = (0..4096).map(|_| AtomicU64::new(0)).collect();
        Self {
            buckets,
            key: RandomState::new(),
            start: Instant::now(),
        }
    }

    /// Scope partitions login, request and subscription limits without sharing plain identifiers.
    pub fn allow(&self, group: u8, value: impl Hash, per_minute: u32) -> bool {
        let index = (self.key.hash_one((group, value)) % self.buckets.len() as u64) as usize;
        let window = self.start.elapsed().as_secs() / 60;
        self.buckets[index]
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |raw| {
                let count = if raw >> 32 == window { raw as u32 } else { 0 };
                if count >= per_minute {
                    None
                } else {
                    Some((window << 32) | u64::from(count + 1))
                }
            })
            .is_ok()
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self::new()
    }
}
