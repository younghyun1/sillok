//! Sharded LRU of immutable encrypted HTTP bodies. Contention always bypasses the cache.
use crate::repository::changes::PageKey;
use bytes::Bytes;
use lru::LruCache;
use std::{
    hash::{BuildHasher, RandomState},
    num::NonZeroUsize,
    sync::Mutex,
    time::{Duration, Instant},
};

const SHARDS: usize = 8;
const ENTRY_OVERHEAD: usize = 192;
const SLOTS: NonZeroUsize = match NonZeroUsize::new(256) {
    Some(count) => count,
    None => NonZeroUsize::MIN,
};

struct Entry {
    body: Bytes,
    inserted: Instant,
}

impl Entry {
    /// Charge a per-record allowance in addition to the exact encoded size.
    fn weight(&self) -> usize {
        self.body.len() + ENTRY_OVERHEAD
    }
}

struct Shard {
    rows: LruCache<PageKey, Entry>,
    used: usize,
}

/// A cache miss or eviction never changes an authoritative result.
pub(crate) struct Memory {
    shards: [Mutex<Shard>; SHARDS],
    hasher: RandomState,
    budget: usize,
    ttl: Duration,
}

impl Memory {
    /// A fixed number of entries and a byte quota limit both large and tiny responses.
    pub(crate) fn new(bytes: usize, ttl: Duration) -> Self {
        Self {
            shards: std::array::from_fn(|_| {
                Mutex::new(Shard {
                    rows: LruCache::new(SLOTS),
                    used: 0,
                })
            }),
            hasher: RandomState::new(),
            budget: bytes / SHARDS,
            ttl,
        }
    }

    /// A per-process random shard assignment resists skew from sequential cursor positions.
    fn shard(&self, key: &PageKey) -> &Mutex<Shard> {
        &self.shards[self.hasher.hash_one(key) as usize % SHARDS]
    }

    /// Expiration is lazy. Idle shards own no maintenance task or timer.
    pub(crate) fn get(&self, key: PageKey) -> Option<Bytes> {
        let mut shard = match self.shard(&key).try_lock() {
            Ok(guard) => guard,
            Err(_) => return None,
        };
        match shard.rows.get(&key) {
            Some(entry) if entry.inserted.elapsed() < self.ttl => return Some(entry.body.clone()),
            None => return None,
            Some(_) => {}
        }
        if let Some(old) = shard.rows.pop(&key) {
            shard.used -= old.weight();
        }
        None
    }

    /// Bytes clones share the response allocation. Evict at insertion even on replacements.
    pub(crate) fn put(&self, key: PageKey, body: &Bytes) {
        if body.len() + ENTRY_OVERHEAD > self.budget {
            return;
        }
        let mut shard = match self.shard(&key).try_lock() {
            Ok(guard) => guard,
            Err(_) => return,
        };
        let row = Entry {
            body: body.clone(),
            inserted: Instant::now(),
        };
        shard.used += row.weight();
        if let Some((_, evicted)) = shard.rows.push(key, row) {
            shard.used -= evicted.weight();
        }
        while shard.used > self.budget {
            match shard.rows.pop_lru() {
                Some((_, old)) => shard.used -= old.weight(),
                None => break,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    /// Replacement and churn must not leak weight, even when every offered key is distinct.
    #[test]
    fn bounded_by_weight_and_entries_and_never_blocks() {
        let memory = Memory::new(8 * 1024 * 1024, Duration::from_secs(120));
        let mut key = PageKey {
            codec: sillok_wire::codec::Codec::Json,
            archive: Uuid::nil(),
            stream: Uuid::nil(),
            generation: Uuid::nil(),
            epoch: 1,
            since: 1,
            floor: 0,
            after: 0,
            head: 1,
        };
        let small = Bytes::from_static(b"page");
        let large = Bytes::from(vec![2; 128 * 1024]);
        for pos in 1..=8000 {
            key.head = pos;
            memory.put(key, &small);
            if pos > 6000 {
                memory.put(key, &large);
            }
        }
        for shard in &memory.shards {
            let guard = shard.lock();
            assert!(guard.is_ok());
            if let Ok(guard) = guard {
                assert!(guard.used <= memory.budget);
                assert!(guard.rows.len() <= SLOTS.get());
                assert_eq!(
                    guard.used,
                    guard.rows.iter().map(|(_, e)| e.weight()).sum::<usize>()
                );
            }
        }
        let guard = memory.shard(&key).lock();
        assert!(guard.is_ok());
        assert!(memory.get(key).is_none());
        memory.put(key, &small);
        drop(guard);
        assert_eq!(memory.get(key), Some(large));
    }
}
