//! A dropped HTTP response must not cancel a commit before its live hint is delivered.

use super::context::{Service, State};
use crate::error::{Error, Result};
use std::{sync::Arc, time::Duration};
use tokio::sync::Semaphore;
use tracing::Instrument;

/// Two pool widths of concurrent writes. Excess requests receive the normal retry response.
const WRITERS: u32 = 16;

/// Only decoded, bounded messages enter this gate. Sockets and body reads stay outside.
pub(super) struct Publications(Arc<Semaphore>);

impl Publications {
    pub(super) fn new() -> Self {
        Self(Arc::new(Semaphore::new(WRITERS as usize)))
    }

    /// The worker owns the permit and finishes even when a timeout or a reset drops the join handle.
    async fn run<T: Send + 'static>(
        &self,
        transaction: impl Future<Output = Result<T>> + Send + 'static,
    ) -> Result<T> {
        let permit = match Arc::clone(&self.0).try_acquire_owned() {
            Ok(value) => value,
            Err(_) => return Err(Error::Busy),
        };
        let worker = tokio::spawn(
            async move {
                let result = transaction.await;
                drop(permit);
                result
            }
            .in_current_span(),
        );
        match worker.await {
            Ok(value) => value,
            Err(error) => {
                tracing::error!(
                    cancelled = error.is_cancelled(),
                    "Publication worker stopped"
                );
                Err(Error::Unavailable)
            }
        }
    }

    /// Drain detached writes after HTTP admission stops. Reserve time for shutdown under Compose.
    pub(super) async fn drain(&self) -> Result<()> {
        match tokio::time::timeout(Duration::from_secs(5), self.0.acquire_many(WRITERS)).await {
            Ok(Ok(all)) => {
                self.0.close();
                drop(all);
                Ok(())
            }
            _ => Err(Error::Unavailable),
        }
    }
}

impl Service {
    /// Stop admitting HTTP work and release live subscribers before draining the listener.
    pub fn stop_admission(&self) {
        self.ready
            .store(false, std::sync::atomic::Ordering::Release);
        self.signal(super::context::Wake::All);
    }

    /// Wait for accepted writes even when a client has already closed its HTTP connection.
    pub async fn drain_writes(&self) -> Result<()> {
        self.publications.drain().await
    }

    /// Keep one owner of the transaction, its post-commit notifications and any verification permit.
    pub(crate) async fn publish<T, F>(
        self: &Arc<Self>,
        transaction: impl FnOnce(State) -> F,
    ) -> Result<T>
    where
        T: Send + 'static,
        F: Future<Output = Result<T>> + Send + 'static,
    {
        self.publications.run(transaction(Arc::clone(self))).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::oneshot;

    /// Simulate a transport dropping its response while the storage driver is waiting for COMMIT.
    #[tokio::test]
    async fn abandoned_request_retains_capacity_and_publishes_once() -> Result<()> {
        let requests = Publications::new();
        let (resume, commit) = oneshot::channel::<()>();
        let (publish, delivered) = oneshot::channel();
        {
            let reply = requests.run(async move {
                if commit.await.is_err() || publish.send(42).is_err() {
                    return Err(Error::Unavailable);
                }
                Ok(())
            });
            tokio::pin!(reply);
            assert!(futures_util::poll!(&mut reply).is_pending());
        }
        let others = match requests.0.try_acquire_many(WRITERS - 1) {
            Ok(value) => value,
            Err(_) => return Err(Error::Unavailable),
        };
        assert!(matches!(
            requests.run(async { Ok(()) }).await,
            Err(Error::Busy)
        ));
        assert!(resume.send(()).is_ok());
        drop(others);
        match requests.drain().await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        assert_eq!(delivered.await, Ok(42));
        assert!(matches!(
            requests.run(async { Ok(()) }).await,
            Err(Error::Busy)
        ));
        Ok(())
    }

    #[tokio::test]
    async fn transaction_error_is_preserved_and_releases_capacity() {
        let jobs = Publications::new();
        assert!(matches!(
            jobs.run(async { Err::<(), _>(Error::Stale) }).await,
            Err(Error::Stale)
        ));
        assert_eq!(jobs.0.available_permits(), WRITERS as usize);
    }
}
