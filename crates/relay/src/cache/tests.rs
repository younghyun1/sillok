//! Cache adapters are substitutable at the history service boundary.
use super::{memory::Memory, policy::Cache};
use crate::{
    error::{Error, Result},
    repository::{
        changes::{Page, PageCache, PageKey, Pages, Probe, Read},
        session::Principal,
    },
    service::history,
};
use bytes::Bytes;
use jiff::Timestamp;
use sillok_wire::transfer::Range;
use std::{
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    time::Duration,
};
use uuid::Uuid;

fn key() -> PageKey {
    PageKey {
        codec: sillok_wire::codec::Codec::Json,
        stream: Uuid::now_v7(),
        archive: Uuid::now_v7(),
        generation: Uuid::now_v7(),
        epoch: 4,
        since: 2,
        floor: 3,
        after: 5,
        head: 10,
    }
}

/// Change exactly one visibility or address component in each comparison.
fn other_scopes(k: PageKey) -> [PageKey; 9] {
    [
        PageKey {
            codec: sillok_wire::codec::Codec::BinaryV1,
            ..k
        },
        PageKey {
            stream: Uuid::now_v7(),
            ..k
        },
        PageKey {
            archive: Uuid::now_v7(),
            ..k
        },
        PageKey {
            generation: Uuid::now_v7(),
            ..k
        },
        PageKey { epoch: 5, ..k },
        PageKey { since: 3, ..k },
        PageKey { floor: 4, ..k },
        PageKey { after: 6, ..k },
        PageKey { head: 11, ..k },
    ]
}

#[test]
fn memory_is_scoped_and_rejects_excessive_budgets() {
    let k = key();
    let cache = Memory::new(1024 * 1024, Duration::from_secs(60));
    let bytes = Bytes::from_static(b"encrypted");
    cache.put(k, &bytes);
    assert_eq!(cache.get(k), Some(bytes.clone()));
    for other in other_scopes(k) {
        assert!(cache.get(other).is_none());
    }
    let short = Memory::new(1024 * 1024, Duration::ZERO);
    short.put(k, &bytes);
    assert!(short.get(k).is_none());
    let tiny = Memory::new(128, Duration::from_secs(60));
    tiny.put(k, &bytes);
    assert!(tiny.get(k).is_none());
    assert!(Cache::memory(0, Duration::from_secs(10)).is_err());
    assert!(Cache::memory(8, Duration::from_secs(3601)).is_err());
    assert!(Cache::memory(257, Duration::from_secs(1)).is_err());
}

#[cfg(feature = "valkey")]
#[test]
fn valkey_values_are_opaque_authenticated_and_scope_bound() -> Result<()> {
    use super::packet::{LIMIT, Protection};
    use crate::identity::secrets::Keys;
    use sillok_link::origin::Origin;
    let keys = match Keys::load(&data_encoding::BASE64URL_NOPAD.encode(&[5; 32])) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let origin = match Origin::parse("https://cache.example.org") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let cipher = match Protection::new(&keys, &origin) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let k = key();
    let address = cipher.address(k);
    let page = Bytes::from_static(b"synthetic sealed fixture payload");
    let raw = match cipher.seal(&address, &page) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(!raw.windows(page.len()).any(|part| part == page));
    assert!(!address.name.contains(&k.stream.to_string()));
    assert!(matches!(cipher.open(&address,raw.clone()),Ok(Some(opened)) if opened==page));
    for other in other_scopes(k) {
        assert!(matches!(
            cipher.open(&cipher.address(other), raw.clone()),
            Ok(None)
        ));
    }
    let mut damaged = raw;
    damaged[0] ^= 1;
    assert!(cipher.open(&address, damaged).is_err());
    assert!(cipher.open(&address, vec![0; LIMIT + 1]).is_err());
    assert!(cipher.open(&address, vec![0; 32]).is_err());
    assert!(matches!(cipher.open(&address, Vec::new()), Ok(None)));
    Ok(())
}

struct FakeLog {
    key: PageKey,
    valid: AtomicBool,
    calls: AtomicUsize,
}

impl FakeLog {
    fn new() -> Self {
        Self {
            key: key(),
            valid: AtomicBool::new(true),
            calls: AtomicUsize::new(0),
        }
    }
    fn read(&self) -> Read {
        Read {
            codec: self.key.codec,
            stream: self.key.stream,
            range: Range {
                generation: self.key.generation,
                after: self.key.after,
                through: Some(self.key.head),
            },
            actor: Principal {
                login: Uuid::nil(),
                account: Uuid::nil(),
                device: Uuid::nil(),
                access: [0; 32],
                expires: Timestamp::UNIX_EPOCH,
                strong: Timestamp::UNIX_EPOCH,
                admin: false,
            },
        }
    }
}

impl Pages for FakeLog {
    async fn snapshot(&self, _: Read, probe: impl FnOnce(PageKey) -> Probe + Send) -> Result<Page> {
        self.calls.fetch_add(1, Relaxed);
        if !self.valid.load(Relaxed) {
            return Err(Error::Forbidden);
        }
        Ok(match probe(self.key) {
            Probe::Remote => Page::Remote(self.key),
            Probe::Hit(bytes) => Page::Hit(bytes),
            Probe::Load => Page::Loaded(self.key, Bytes::from_static(b"stored")),
        })
    }
}

#[tokio::test]
async fn a_local_hit_still_requires_a_valid_grant() -> Result<()> {
    let source = FakeLog::new();
    let cache = match Cache::memory(1, Duration::from_secs(60)) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    for _ in 0..2 {
        let result = match history::page(&source, &cache, source.read()).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(result, "stored");
    }
    source.valid.store(false, Relaxed);
    assert!(matches!(
        history::page(&source, &cache, source.read()).await,
        Err(Error::Forbidden)
    ));
    assert_eq!(source.calls.load(Relaxed), 3);
    assert_eq!(cache.counts().memory_hits, 1);
    assert_eq!(cache.counts().loads, 1);
    Ok(())
}

/// Simulate a membership withdrawal while an external request is outstanding.
struct Miss<'a>(&'a FakeLog);

impl PageCache for Miss<'_> {
    fn probe(&self, _: PageKey) -> Probe {
        Probe::Remote
    }
    async fn fetch(&self, _: PageKey) -> Option<Bytes> {
        self.0.valid.store(false, Relaxed);
        None
    }
    async fn store(&self, _: PageKey, _: &Bytes) {}
}

#[tokio::test]
async fn a_remote_miss_must_renew_authorization() {
    let source = FakeLog::new();
    let result = history::page(&source, &Miss(&source), source.read()).await;
    assert!(matches!(result, Err(Error::Forbidden)));
    assert_eq!(source.calls.load(Relaxed), 2);
}
