//! Bounded ownership transfer. A task on the network runtime cannot borrow the writer across await.

use crate::error::{Error, Result};
use sillok::{error::SillokError, vault::profile::Vault};
use std::sync::Arc;
use tokio::sync::oneshot;

pub struct Job(Box<dyn FnOnce(&mut Vault) + Send>);

impl Job {
    /// Only the storage owner is permitted to execute a job.
    pub fn run(self, vault: &mut Vault) {
        (self.0)(vault);
    }
}

/// Arc shares one immutable enqueue capability between login and stream processing.
#[derive(Clone)]
pub struct Store(Arc<dyn Fn(Job) -> bool + Send + Sync>);

impl Store {
    /// Return false when the bounded mailbox is full or has been closed for locking.
    pub fn new(enqueue: impl Fn(Job) -> bool + Send + Sync + 'static) -> Self {
        Self(Arc::new(enqueue))
    }

    /// No database handle or borrowed statement crosses threads.
    pub async fn call<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut Vault) -> std::result::Result<T, SillokError> + Send + 'static,
    ) -> Result<T> {
        let (sender, receiver) = oneshot::channel();
        let job = Job(Box::new(move |vault| {
            if !sender.is_closed() && sender.send(operation(vault)).is_err() {
                tracing::debug!("Vault job recipient closed");
            }
        }));
        if !(self.0)(job) {
            return Err(Error::Busy);
        }
        match receiver.await {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => Err(error.into()),
            Err(_) => Err(Error::Locked),
        }
    }
}

/// Only bounded crypto jobs use the runtime blocking pool. No remote waits on these threads.
pub async fn crypto<T: Send + 'static>(
    operation: impl FnOnce() -> std::result::Result<T, SillokError> + Send + 'static,
) -> Result<T> {
    match tokio::task::spawn_blocking(operation).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(error.into()),
        Err(_) => Err(Error::Locked),
    }
}
