//! Process resources shared by the HTTP service and event channel.

use super::{limit::Limits, publication::Publications};
use crate::identity::gate::Gate;
use crate::{
    cache::policy::Cache,
    database::{connect::Pool, postgres::Postgres},
};
use sillok_link::origin::Origin;
use sillok_wire::protocol::Hint;
use std::sync::Arc;
use tokio::sync::{Semaphore, broadcast};
use uuid::Uuid;

/// Clients always reconcile from durable cursors. No secret or content appears on this channel.
#[derive(Clone, Copy)]
pub enum Wake {
    Change(Hint),
    Applied { stream: Uuid, source: Uuid },
    Roster(Uuid),
    Device(Uuid),
    Session(Uuid),
    Account(Uuid),
    All,
}

/// One instance owns a bounded fanout. A database listener may relay invalidations between instances.
pub struct Service {
    pub(crate) store: Postgres,
    pub cache: Cache,
    pub push: Option<crate::push::dispatch::Bridge>,
    pub origin: Origin,
    pub gate: Gate,
    pub limits: Limits,
    pub hints: broadcast::Sender<Wake>,
    pub(super) publications: Publications,
    pub reads: Semaphore,
    pub crypto: Arc<Semaphore>,
    #[cfg(feature = "quic")]
    pub tickets: crate::routes::quic::Tickets,
    pub sockets: Arc<Semaphore>,
    pub ready: std::sync::atomic::AtomicBool,
}

pub type State = Arc<Service>;

impl Service {
    /// Fixed admission budgets bound concurrent buffers, expensive signatures and parked stream handles.
    pub fn shared(
        pool: Pool,
        origin: Origin,
        gate: Gate,
        providers: Option<crate::push::dispatch::Providers>,
    ) -> State {
        Self::with_cache(pool, origin, gate, providers, Cache::default())
    }
    /// Bind durable storage and disposable page repositories once, before starting listeners.
    pub fn with_cache(
        pool: Pool,
        origin: Origin,
        gate: Gate,
        providers: Option<crate::push::dispatch::Providers>,
        cache: Cache,
    ) -> State {
        let (hints, _) = broadcast::channel(512);
        let store = Postgres::new(pool);
        let push = providers.map(|p| p.start(store.clone()));
        Arc::new(Self {
            push,
            store,
            cache,
            origin,
            gate,
            hints,
            limits: Limits::new(),
            publications: Publications::new(),
            reads: Semaphore::new(48),
            crypto: Arc::new(Semaphore::new(4)),
            #[cfg(feature = "quic")]
            tickets: crate::routes::quic::Tickets::default(),
            sockets: Arc::new(Semaphore::new(512)),
            ready: std::sync::atomic::AtomicBool::new(true),
        })
    }

    /// The absence of active subscribers never changes the commit result.
    pub fn signal(&self, event: Wake) {
        if self.hints.send(event).is_err() {
            tracing::trace!("No active subscribers");
        }
    }
}
