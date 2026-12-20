//! A fixed amount of rate-limit state, independent of client-supplied keys.

use std::{
    hash::{BuildHasher, Hash, RandomState},
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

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
