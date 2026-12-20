//! The durable change log and disposable representations have different trust boundaries.
use super::session::Principal;
use crate::error::Result;
use bytes::Bytes;
use sillok_wire::{
    codec::Codec,
    directory::ReceiptState,
    protocol::Cursor,
    transfer::{Accepted, Range, Upload},
};
use uuid::Uuid;

/// All fields are resolved under one live grant. Include the exact disclosure limits of both
/// operation rows and batch proofs so two devices only share identical visibility.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct PageKey {
    pub codec: Codec,
    pub archive: Uuid,
    pub stream: Uuid,
    pub generation: Uuid,
    pub epoch: i64,
    pub since: i64,
    pub floor: i64,
    pub after: i64,
    pub head: i64,
}

/// A range may omit the upper bound. Only the authoritative snapshot may choose the head.
#[derive(Clone, Copy)]
pub(crate) struct Read {
    pub codec: Codec,
    pub actor: Principal,
    pub stream: Uuid,
    pub range: Range,
}

/// The synchronous probe runs after authentication, inside the storage snapshot.
pub(crate) enum Probe {
    Hit(Bytes),
    #[cfg_attr(not(feature = "valkey"), allow(dead_code))]
    Remote,
    Load,
}

/// A remote lookup may only begin after releasing the original database transaction.
pub(crate) enum Page {
    Hit(Bytes),
    Remote(PageKey),
    Loaded(PageKey, Bytes),
}

/// Validate the live session, grants and cursor before executing the synchronous probe.
/// A miss can load the selected immutable rows in the same transaction.
pub(crate) trait Pages: Sync {
    fn snapshot(
        &self,
        read: Read,
        probe: impl FnOnce(PageKey) -> Probe + Send,
    ) -> impl Future<Output = Result<Page>> + Send;
}

/// Cache entries hold only encoded delivery bodies. There is no interface for caching grants.
pub(crate) trait PageCache: Sync {
    /// This path must never wait on I/O or a contended lock.
    fn probe(&self, key: PageKey) -> Probe;
    /// A failed remote lookup is a miss, never a successful empty page.
    fn fetch(&self, key: PageKey) -> impl Future<Output = Option<Bytes>> + Send;
    /// Persistence is already complete. A cache failure cannot change the outcome.
    fn store(&self, key: PageKey, body: &Bytes) -> impl Future<Output = ()> + Send;
}

/// Mutations remain atomic under the stream head lock regardless of caching policy.
pub(crate) trait Changes: Sync {
    /// Distinguish a committed change from a retry that only recovers an existing receipt.
    fn append(
        &self,
        actor: Principal,
        stream: Uuid,
        batch: Upload,
        size: usize,
        large: bool,
    ) -> impl Future<Output = Result<(Accepted, bool)>> + Send;
    fn acknowledge(
        &self,
        actor: Principal,
        stream: Uuid,
        cursor: Cursor,
    ) -> impl Future<Output = Result<(ReceiptState, bool)>> + Send;
}
