//! Explicit operations serialize with background rounds. Standby never schedules a reconnect.

use crate::{
    error::{Error, Result},
    queue::Message,
    runtime::{Clock, Receipts},
    session::{self, Active},
    worker::Worker,
};
use sillok::local::{
    api::Reply,
    network::{Control, Response},
};
use tokio::time::Instant;

impl Worker {
    pub(crate) async fn command(&mut self, message: Message) {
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
            } => self.begin(origin, strict, invite, false).await,
            Control::MobileConnect {
                origin,
                strict,
                invite,
            } => self.begin(origin, strict, invite, true).await,
            Control::Callback { url } => {
                let Some(sender) = self.redirect.take() else {
                    return Err(Error::Login);
                };
                if sender.send(url).is_err() {
                    return Err(Error::Login);
                }
                Ok(Response::Done)
            }
            Control::Standby { paused } => {
                self.paused = paused;
                match self.load().await {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                if paused {
                    self.status(false, None).await;
                }
                Ok(Response::Done)
            }
            Control::CatchUp => self.catch_up().await,
            Control::Cancel => {
                self.redirect = None;
                self.login = None;
                self.status(self.live.is_some(), None).await;
                Ok(Response::Done)
            }
            Control::Transport { quic } => {
                if quic && (!cfg!(feature = "quic") || self.route.is_local()) {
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
                self.redirect = None;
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
                    Control::Inventory
                        | Control::Contact { .. }
                        | Control::InviteAccount { .. }
                        | Control::Push { .. }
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
impl Worker {
    /// Only mobile clients supply redirects. Desktop uses a one-shot loopback listener.
    async fn begin(
        &mut self,
        origin: String,
        strict: bool,
        invite: Option<String>,
        mobile: bool,
    ) -> Result<Response> {
        let (tx, rx) = if mobile {
            let (tx, rx) = tokio::sync::oneshot::channel();
            (Some(tx), Some(rx))
        } else {
            (None, None)
        };
        let (url, pending) = match session::begin(
            self.store.clone(),
            origin,
            strict,
            invite,
            self.ca.as_deref(),
            &self.route,
            rx,
        )
        .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        self.redirect = tx;
        self.login = Some(pending);
        Ok(Response::Browser { url })
    }

    /// A mobile wake runs a bounded catch-up without starting a permanent background stream.
    async fn catch_up(&mut self) -> Result<Response> {
        let mut active = match self.active.take() {
            Some(active) => active,
            None => {
                let saved =
                    match Active::load(self.store.clone(), self.ca.as_deref(), &self.route).await {
                        Ok(value) => value,
                        Err(error) => return Err(error),
                    };
                let Some(saved) = saved else {
                    return Err(Error::Login);
                };
                saved
            }
        };
        let refresh = active.renewal() <= Instant::now();
        if refresh {
            self.live = None;
        }
        let result = bounded(&mut active, refresh).await;
        if !self.paused {
            self.active = Some(active);
            if refresh || self.live.is_none() {
                self.restart();
            }
        }
        result
    }
}

/// Release control between bounded rounds. Further events remain durably queued.
async fn bounded(active: &mut Active, refresh: bool) -> Result<Response> {
    if refresh {
        match active.refresh().await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    for index in 0..4 {
        let receipts = if index == 0 {
            Receipts::All
        } else {
            Receipts::None
        };
        let more = match active.round(&receipts).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if !more {
            return Ok(Response::Done);
        }
    }
    Err(Error::Busy)
}
