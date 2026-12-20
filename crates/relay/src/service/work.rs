//! Admission for blocking operations that may outlive the HTTP request.
use crate::error::{Error, Result};
use std::sync::Arc;
use tokio::sync::Semaphore;

/// Acquire before queueing. A disconnected caller cannot release a running worker's permit.
pub(crate) async fn blocking<T: Send + 'static>(
    capacity: &Arc<Semaphore>,
    job: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    let permit = match Arc::clone(capacity).try_acquire_owned() {
        Ok(value) => value,
        Err(_) => return Err(Error::Busy),
    };
    match tokio::task::spawn_blocking(move || {
        let result = job();
        drop(permit);
        result
    })
    .await
    {
        Ok(value) => value,
        Err(_) => Err(Error::Unavailable),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        sync::oneshot,
        time::{Duration, timeout},
    };

    /// A second operation cannot run until the first blocking closure actually exits.
    #[tokio::test]
    async fn disconnected_request_does_not_free_capacity() -> Result<()> {
        let capacity = Arc::new(Semaphore::new(1));
        let slots = Arc::clone(&capacity);
        let (started, ready) = oneshot::channel();
        let (release, done) = oneshot::channel();
        let request = tokio::spawn(async move {
            blocking(&slots, move || {
                if started.send(()).is_err() || done.blocking_recv().is_err() {
                    return Err(Error::Unavailable);
                }
                Ok(())
            })
            .await
        });
        let limit = Duration::from_secs(5);
        if !matches!(timeout(limit, ready).await, Ok(Ok(()))) {
            return Err(Error::Unavailable);
        }
        request.abort();
        assert!(matches!(request.await, Err(error) if error.is_cancelled()));
        assert!(matches!(
            blocking(&capacity, || Ok(())).await,
            Err(Error::Busy)
        ));
        if release.send(()).is_err() {
            return Err(Error::Unavailable);
        }
        match timeout(limit, capacity.acquire()).await {
            Ok(Ok(permit)) => drop(permit),
            _ => return Err(Error::Unavailable),
        }
        assert!(matches!(
            blocking(&capacity, || Err::<(), _>(Error::Invalid)).await,
            Err(Error::Invalid)
        ));
        assert_eq!(capacity.available_permits(), 1);
        Ok(())
    }
}
