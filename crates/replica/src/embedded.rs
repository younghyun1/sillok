//! A native process can own a single encrypted writer without running desktop IPC or tray services.

use crate::{
    error::{Error, Result},
    queue::{self, Sender},
    store::{Job, Store},
    worker::Worker,
};
use jiff::Timestamp;
use sillok::{
    local::{
        api::{Reply, Request},
        network::Control,
    },
    vault::profile::Vault,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio::{
    sync::{mpsc, oneshot, watch},
    task::JoinHandle,
};

/// One writer plus the foreground network runtime. Closing invalidates every cloned client.
pub struct Host {
    session: sillok::vault::session::Session,
    client: Client,
    writer: Option<JoinHandle<()>>,
    network: Option<JoinHandle<()>>,
    stop: mpsc::Sender<Option<Job>>,
}

/// Clones contain bounded senders and a change receiver. No vault key crosses the app boundary.
#[derive(Clone)]
pub struct Client {
    pub store: Store,
    queue: Sender,
    closed: Arc<AtomicBool>,
    updates: watch::Receiver<i64>,
}

impl Host {
    /// Start only after unlock. Begin suspended for background notification callbacks.
    pub fn start(mut vault: Vault, ca: Option<Vec<u8>>, paused: bool) -> Self {
        let session = vault.session();
        let (tasks, mut jobs) = mpsc::channel::<Option<Job>>(64);
        let (updates, rx) = watch::channel(-1);
        let closed = Arc::new(AtomicBool::new(false));
        let stopping = closed.clone();
        let writer = tokio::task::spawn_blocking(move || {
            while !stopping.load(Ordering::Acquire) {
                match vault.generation() {
                    Ok(generation) => {
                        updates.send_if_modified(|previous| {
                            if *previous == generation {
                                return false;
                            }
                            *previous = generation;
                            true
                        });
                    }
                    Err(error) => {
                        tracing::error!(code = error.code(), "Cannot read vault generation");
                        break;
                    }
                }
                let Some(Some(task)) = jobs.blocking_recv() else {
                    break;
                };
                if stopping.load(Ordering::Acquire) || session.remaining().is_zero() {
                    break;
                }
                task.run(&mut vault);
            }
            stopping.store(true, Ordering::Release);
            drop(vault);
        });
        let (queue, events) = queue::channel();
        let inbox = tasks.clone();
        let store = Store::new(move |job| inbox.try_send(Some(job)).is_ok());
        let mut worker = Worker::new(events, store.clone(), ca);
        worker.paused = paused;
        let expiry = tasks.clone();
        let ended = Arc::clone(&closed);
        let network = tokio::spawn(async move {
            tokio::select! {
                _=worker.run()=>{},
                _=tokio::time::sleep(session.remaining())=>{
                    ended.store(true,Ordering::Release);
                    // A full queue already wakes the writer, which checks expiry before every job.
                    if expiry.try_send(None).is_err(){tracing::debug!("Session writer already waking");}
                }
            }
        });
        let client = Client {
            store,
            queue,
            closed,
            updates: rx,
        };
        Self {
            session,
            client,
            writer: Some(writer),
            network: Some(network),
            stop: tasks,
        }
    }

    /// Suspend can delay the runtime timer. Check wall time at every native entry as well.
    pub fn remaining(&self) -> std::time::Duration {
        if self.client.closed.load(Ordering::Acquire) {
            return std::time::Duration::ZERO;
        }
        self.session.remaining()
    }

    pub fn client(&self) -> Client {
        self.client.clone()
    }

    /// Stop new calls before releasing the database lock and the device signing keys.
    fn stop(&self) {
        self.client.closed.store(true, Ordering::Release);
        if let Some(network) = &self.network {
            network.abort();
        }
        // A full inbox already guarantees the blocked writer will wake.
        if self.stop.try_send(None).is_err() {
            tracing::trace!("Writer stopping with pending work");
        }
    }

    /// Wait for the current transaction before reporting a successful seal to native code.
    pub async fn close(mut self) -> Result<()> {
        self.stop();
        if let Some(network) = self.network.take()
            && let Err(error) = network.await
            && !error.is_cancelled()
        {
            tracing::error!("Network task stopped unexpectedly");
        }
        if let Some(writer) = self.writer.take()
            && writer.await.is_err()
        {
            return Err(Error::Locked);
        }
        Ok(())
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Client {
    /// All view invalidations are coalesced. A new subscriber always sees the latest committed revision.
    pub async fn changed(&self, after: i64) -> Result<i64> {
        let mut rx = self.updates.clone();
        loop {
            if self.closed.load(Ordering::Acquire) {
                return Err(Error::Locked);
            }
            let value = *rx.borrow_and_update();
            if value >= 0 && value != after {
                return Ok(value);
            }
            if rx.changed().await.is_err() {
                return Err(Error::Locked);
            }
        }
    }

    /// Authentication and sync are always explicit. Network requests never own the writer.
    pub async fn network(&self, control: Control) -> Result<Reply> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Error::Locked);
        }
        let (tx, rx) = oneshot::channel();
        self.queue.submit(control, move |reply| {
            if tx.send(reply).is_err() {
                tracing::trace!("Client stopped before network response");
            }
        });
        match rx.await {
            Ok(value) if !self.closed.load(Ordering::Acquire) => Ok(value),
            _ => Err(Error::Locked),
        }
    }

    /// Publish and remove exactly one mobile draft in the same transaction.
    pub async fn commit_edit(
        &self,
        slot: sillok_core::client::Ref,
        mutations: Vec<sillok_core::client::Mutation>,
    ) -> Result<()> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Error::Locked);
        }
        let pending = match self
            .store
            .call(
                move |vault| match vault.commit_edit(slot, mutations, Timestamp::now()) {
                    Ok(_) => vault.pending(),
                    Err(error) => Err(error),
                },
            )
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if let Some(urgent) = pending {
            self.queue.dirty(urgent);
        }
        Ok(())
    }

    /// Apply native writes locally, then inspect priority in the same owner turn.
    pub async fn request(&self, request: Request) -> Result<Reply> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Error::Locked);
        }
        match request {
            Request::Wait { generation } => {
                let current = match self.changed(generation).await {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                return Ok(Reply::Changed(current));
            }
            Request::Network(control) => return self.network(*control).await,
            Request::Lock | Request::Work(_) | Request::TestAlert | Request::ForgetDevice => {
                return Err(Error::Unsupported);
            }
            _ => {}
        }
        let write = matches!(
            request,
            Request::Save { .. }
                | Request::Travel { apply: true, .. }
                | Request::Patch { .. }
                | Request::Act { .. }
                | Request::Click { .. }
        );
        let (reply, pending) = match self
            .store
            .call(move |vault| match vault.handle(request, Timestamp::now()) {
                Ok(reply) if write => match vault.pending() {
                    Ok(p) => Ok((reply, p)),
                    Err(error) => Err(error),
                },
                Ok(reply) => Ok((reply, None)),
                Err(error) => Err(error),
            })
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if self.closed.load(Ordering::Acquire) {
            return Err(Error::Locked);
        }
        if let Some(urgent) = pending {
            self.queue.dirty(urgent);
        }
        Ok(reply)
    }
}
