//! Start after unlock, park without polling, and cancel all outstanding work on Lock Vault.

use crate::{
    error::{Error, Result},
    queue::{Message, Receiver},
    runtime::{Clock, Event, Receipts},
    session::{self, Active, Login},
    store::Store,
};
use sillok::local::{
    api::Reply,
    network::{Control, Response},
};
use sillok_link::live::Live;
use sillok_wire::transfer::Notice;
use tokio::time::Instant;

pub struct Worker {
    queue: Receiver,
    store: Store,
    ca: Option<Vec<u8>>,
    active: Option<Active>,
    login: Option<Login>,
    live: Option<Live>,
    clock: Clock,
    receipts: Receipts,
}

impl Worker {
    /// A private service may install a dedicated trust anchor. No additional public roots are used.
    pub fn new(queue: Receiver, store: Store, ca: Option<Vec<u8>>) -> Self {
        Self {
            queue,
            store,
            ca,
            active: None,
            login: None,
            live: None,
            clock: Clock::default(),
            receipts: Receipts::All,
        }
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

    async fn load(&mut self) -> Result<()> {
        self.live = None;
        self.active = None;
        self.clock = Clock::default();
        let session = match Active::load(self.store.clone(), self.ca.as_deref()).await {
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
            let channel = match active.user().subscribe(active.mode).await {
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

    fn restart(&mut self) {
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

    async fn status(&mut self, online: bool, code: Option<&'static str>) {
        if let Err(error) = self
            .store
            .call(move |vault| vault.connected(online, code))
            .await
        {
            tracing::warn!(code = error.code(), "Cannot persist connection status");
        }
    }

    async fn command(&mut self, message: Message) {
        let reply = match self.perform(message.command).await {
            Ok(response) => Reply::Network(response),
            Err(error) => error.reply(),
        };
        (message.complete)(reply);
    }

    async fn perform(&mut self, control: Control) -> Result<Response> {
        match control {
            Control::Connect {
                origin,
                strict,
                invite,
            } => {
                let (url, pending) = match session::begin(
                    self.store.clone(),
                    origin,
                    strict,
                    invite,
                    self.ca.as_deref(),
                )
                .await
                {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                self.login = Some(pending);
                Ok(Response::Browser { url })
            }
            Control::Cancel => {
                self.login = None;
                self.status(self.live.is_some(), None).await;
                Ok(Response::Done)
            }
            Control::Transport { quic } => {
                if quic && !cfg!(feature = "quic") {
                    return Err(Error::Unsupported);
                }
                match self.store.call(move |vault| vault.set_quic(quic)).await {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                match self.load().await {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                Ok(Response::Done)
            }
            Control::SignOut => {
                self.live = None;
                self.login = None;
                self.clock = Clock::default();
                let active = self.active.take();
                match self.store.call(|vault| vault.forget_session()).await {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                if let Some(session) = active {
                    match session.user().logout().await {
                        Ok(_) => {}
                        Err(error) => return Err(error.into()),
                    }
                }
                Ok(Response::Done)
            }
            Control::Sync => {
                if self.active.is_none() {
                    return Err(Error::Login);
                }
                self.restart();
                Ok(Response::Done)
            }
            command => {
                let Some(active) = &self.active else {
                    return Err(Error::Login);
                };
                let mutation = !matches!(
                    command,
                    Control::Contact { .. } | Control::InviteAccount { .. } | Control::Push { .. }
                );
                let response = active.execute(command).await;
                if mutation {
                    self.restart();
                }
                response
            }
        }
    }
}
