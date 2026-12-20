//! Start after unlock, park without polling, and cancel all outstanding work on Lock Vault.

use crate::{
    error::{Error, Result},
    queue::Receiver,
    runtime::{Clock, Event, Receipts},
    session::{Active, Login},
    store::Store,
};
use sillok::local::network::Control;
use sillok_link::live::Live;
pub use sillok_link::route::Route;
use sillok_wire::transfer::Notice;
use tokio::time::Instant;

pub struct Worker {
    queue: Receiver,
    pub(crate) store: Store,
    pub(crate) route: Route,
    pub(crate) ca: Option<Vec<u8>>,
    pub(crate) active: Option<Active>,
    pub(crate) login: Option<Login>,
    pub(crate) live: Option<Live>,
    pub(crate) clock: Clock,
    pub(crate) receipts: Receipts,
    pub(crate) redirect: Option<tokio::sync::oneshot::Sender<String>>,
    pub(crate) paused: bool,
}

impl Worker {
    /// A private service may install a dedicated trust anchor. No additional public roots are used.
    pub fn new(queue: Receiver, store: Store, ca: Option<Vec<u8>>) -> Self {
        Self {
            queue,
            store,
            ca,
            route: Route::default(),
            active: None,
            login: None,
            redirect: None,
            paused: false,
            live: None,
            clock: Clock::default(),
            receipts: Receipts::All,
        }
    }

    /// A local relay route is chosen by the launching process and never replicated.
    pub fn via(mut self, route: Route) -> Self {
        self.route = route;
        self
    }

    /// Dropping this future releases the HTTP pool, live channel, session and login verifier.
    pub async fn run(mut self) {
        let mut git = crate::git::worker::Lane::start(self.store.clone());
        if let Err(error) = self.load().await {
            self.failure(&error).await;
        }
        loop {
            let event = self
                .clock
                .next(
                    &mut self.queue,
                    &mut self.live,
                    &mut self.login,
                    self.active.is_some(),
                )
                .await;
            match event {
                Event::Shutdown => break,
                Event::Request(message) => match message.command {
                    Control::Git { .. } | Control::SyncGit { .. } => git.manual(message),
                    Control::SignOut => {
                        git = crate::git::worker::Lane::start(self.store.clone());
                        self.command(message).await;
                    }
                    _ => self.command(message).await,
                },
                Event::Login(result) => {
                    self.login = None;
                    self.redirect = None;
                    match result {
                        Ok(()) => {
                            if let Err(error) = self.load().await {
                                self.failure(&error).await;
                            }
                        }
                        Err(error) => self.failure(&error).await,
                    }
                }
                Event::Hint(hint) => self.hint(hint).await,
                Event::Drive | Event::Renew => {
                    if let Err(error) = self.drive(matches!(event, Event::Renew)).await {
                        self.failure(&error).await;
                    }
                }
                Event::Git => {
                    self.clock.fallback = None;
                    if self.clock.offline.is_some() {
                        git.automatic();
                    }
                }
            }
        }
    }

    pub(crate) async fn load(&mut self) -> Result<()> {
        self.live = None;
        self.active = None;
        self.clock = Clock::default();
        if self.paused {
            return Ok(());
        }
        let session = match Active::load(self.store.clone(), self.ca.as_deref(), &self.route).await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        self.active = session;
        if self.active.is_some() {
            self.status(false, None).await;
            self.restart();
        }
        Ok(())
    }

    /// A single round never waits on the network while holding a database transaction.
    async fn drive(&mut self, renew: bool) -> Result<()> {
        self.clock.due = None;
        let Some(active) = &mut self.active else {
            return Ok(());
        };
        if renew || active.renewal() <= Instant::now() {
            self.live = None;
            match active.refresh().await {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        if self.live.is_none() {
            let channel = match active.user().preferred(active.mode).await {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            self.live = Some(channel);
            self.receipts = Receipts::All;
        }
        let more = match active.round(&self.receipts).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let changed = matches!(self.receipts, Receipts::All) || self.clock.failures > 0;
        self.receipts = Receipts::None;
        self.clock.ready(active);
        if changed {
            self.status(true, None).await;
        }
        if more {
            self.clock.due = Some(Instant::now());
        }
        Ok(())
    }

    async fn hint(&mut self, hint: Result<Notice>) {
        match hint {
            Ok(Notice::Changed(_)) => self.clock.due = Some(Instant::now()),
            Ok(Notice::Applied(id)) => {
                self.receipts.invalidate(id);
                let at = Instant::now() + std::time::Duration::from_millis(150);
                if self.clock.due.is_none_or(|next| next > at) {
                    self.clock.due = Some(at);
                }
            }
            Ok(Notice::Reconcile) => self.restart(),
            Ok(Notice::Expired) => self.clock.refresh = Some(Instant::now()),
            Ok(Notice::Revoked) => self.failure(&Error::Login).await,
            Ok(Notice::Ready) => self.failure(&Error::Integrity).await,
            Err(error) => self.failure(&error).await,
        }
    }

    pub(crate) fn restart(&mut self) {
        self.live = None;
        self.receipts = Receipts::All;
        self.clock.paused = false;
        self.clock.due = Some(Instant::now());
    }

    async fn failure(&mut self, error: &Error) {
        self.live = None;
        self.clock.failed(error);
        self.status(false, Some(error.code())).await;
    }

    pub(crate) async fn status(&mut self, online: bool, code: Option<&'static str>) {
        let quic = self
            .live
            .as_ref()
            .is_some_and(|live| live.transport() == sillok_link::live::Transport::Quic);
        if let Err(error) = self
            .store
            .call(move |vault| vault.connection_state(online, quic, code))
            .await
        {
            tracing::warn!(code = error.code(), "Cannot persist connection status");
        }
    }
}
