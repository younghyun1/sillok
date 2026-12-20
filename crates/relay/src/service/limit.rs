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

/// Keep independent quotas even when two identities hash to the same slot.
/// A burst of page reads must never consume login or subscription capacity.
#[derive(Clone, Copy)]
#[repr(usize)]
pub enum Traffic {
    Request,
    Authentication,
    Account,
    Exchange,
    Feed,
    #[cfg(feature = "quic")]
    Ticket,
    #[cfg(feature = "quic")]
    Connection,
    Push,
}

impl Traffic {
    /// A reconnect can refresh receipts for every archive on several devices at once.
    const fn per_minute(self) -> u32 {
        match self {
            Self::Request => 24_000,
            Self::Authentication => 600,
            Self::Account => 12_000,
            Self::Exchange | Self::Push => 60,
            Self::Feed => 120,
            #[cfg(feature = "quic")]
            Self::Ticket => 120,
            #[cfg(feature = "quic")]
            Self::Connection => 600,
        }
    }
}

const SLOTS: usize = 4096;
const CLASSES: usize = Traffic::Push as usize + 1;

/// Peers in the same class deliberately share capacity on collision. A new
/// address never allocates a cache entry. Maximum storage is 256 KiB.
pub struct Limits {
    buckets: Box<[[AtomicU64; CLASSES]]>,
    key: RandomState,
    start: Instant,
}

impl Limits {
    /// A fixed per-process allocation is sufficient for a small self-hosted instance.
    pub fn new() -> Self {
        let buckets = (0..SLOTS)
            .map(|_| std::array::from_fn(|_| AtomicU64::new(0)))
            .collect();
        Self {
            buckets,
            key: RandomState::new(),
            start: Instant::now(),
        }
    }

    /// The keyed hash controls only the peer slot. Request classes have distinct counters.
    pub fn allow(&self, traffic: Traffic, value: impl Hash) -> bool {
        let index = self.key.hash_one(value) as usize % SLOTS;
        let per_minute = traffic.per_minute();
        let window = self.start.elapsed().as_secs() / 60;
        self.buckets[index][traffic as usize]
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The same hash exercises all counters in one slot without relying on a random collision.
    #[test]
    fn busy_readers_cannot_consume_another_traffic_budget() {
        let limits = Limits::new();
        for class in [
            Traffic::Request,
            Traffic::Account,
            Traffic::Authentication,
            Traffic::Exchange,
            Traffic::Feed,
            #[cfg(feature = "quic")]
            Traffic::Ticket,
            #[cfg(feature = "quic")]
            Traffic::Connection,
            Traffic::Push,
        ] {
            for _ in 0..class.per_minute() {
                assert!(limits.allow(class, 42_u64));
            }
            assert!(!limits.allow(class, 42_u64));
        }
    }
}
