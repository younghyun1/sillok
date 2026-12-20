//! A directory snapshot permits bounded concurrent transfer between independent bindings.
use crate::{
    error::{Error, Result},
    runtime::Receipts,
    session::Active,
};
use futures_util::{StreamExt, stream::FuturesUnordered};
use jiff::Timestamp;
use sillok::{
    error::SillokError,
    vault::replica::{
        outbox::Route,
        schedule::{Step, Work},
    },
};
use sillok_link::{Error as Link, client::User};
use sillok_wire::directory::Head;

/// Limit simultaneous response buffers, verifier jobs and pressure on the single writer.
const IN_FLIGHT: usize = 4;

/// Poll borrowed futures in this task. A fatal failure drops outstanding
/// requests and never starts the remainder of the directory.
async fn overlap<'a, T, F>(items: &'a [T], mut operation: impl FnMut(&'a T) -> F) -> Result<bool>
where
    F: Future<Output = Result<bool>>,
{
    let mut running = FuturesUnordered::new();
    let mut remaining = items.iter();
    for item in remaining.by_ref().take(IN_FLIGHT) {
        running.push(operation(item));
    }
    let mut more = false;
    while let Some(result) = running.next().await {
        match result {
            Ok(pending) => more |= pending,
            Err(error) => return Err(error),
        }
        if let Some(item) = remaining.next() {
            running.push(operation(item));
        }
    }
    Ok(more)
}

impl Active {
    /// Serialize discovery, recovery and membership changes in directory order.
    /// All ordinary work is scoped to this call, including its session borrow.
    pub(crate) async fn round(&self, receipts: &Receipts) -> Result<bool> {
        let (heads, user) = match self.user().directory().await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut plan = match self
            .store
            .call(move |v| v.sync_plan(&heads, Timestamp::now()))
            .await
        {
            Ok(value) => value,
            Err(Error::Store(SillokError::Protection(_))) => return Err(Error::Integrity),
            Err(error) => return Err(error),
        };
        plan.retain(|step| {
            !matches!(step.work, Work::Current(_)) || receipts.needs(step.head.scope.stream)
        });
        let mut more = false;
        for group in plan
            .chunk_by(|a, b| !matches!(a.work, Work::Inspect) && !matches!(b.work, Work::Inspect))
        {
            let result = match group {
                [step] => self.run_step(&user, step, receipts).await,
                _ => overlap(group, |step| self.run_step(&user, step, receipts)).await,
            };
            match result {
                Ok(pending) => more |= pending,
                Err(error) => return Err(error),
            }
        }
        Ok(more)
    }

    /// Record isolated failures without suppressing other streams. Successful
    /// known bindings already have no error to clear in the captured snapshot.
    async fn run_step(&self, user: &User<'_>, step: &Step, receipts: &Receipts) -> Result<bool> {
        let head = step.head;
        let id = head.scope.archive;
        let refresh = receipts.needs(head.scope.stream);
        let result = match step.work {
            Work::Inspect => self.inspect(user, head, refresh).await,
            Work::Transfer(pin) => self.stream(user, head, pin, refresh).await,
            Work::Current(pin) => match self.acknowledge(user, pin).await {
                Ok(()) => Ok(false),
                Err(error) => Err(error),
            },
        };
        let (more, code) = match result {
            Ok(more) if !matches!(step.work, Work::Inspect) => return Ok(more),
            Ok(more) => (more, head.blocked.then_some("remove_revoked_devices")),
            Err(error)
                if error.is_retryable()
                    || matches!(
                        error,
                        Error::Link(Link::Authentication | Link::Trust) | Error::Locked
                    ) =>
            {
                return Err(error);
            }
            Err(error) => {
                let code = error.code();
                tracing::warn!(code, "Stream reconciliation held");
                (false, Some(code))
            }
        };
        match self
            .store
            .call(move |vault| vault.sync_error(id, Route::Service, code))
            .await
        {
            Ok(()) => Ok(more),
            Err(error) => Err(error),
        }
    }

    /// Obtain a fresh pin after earlier transitions before inspecting an unfamiliar binding.
    async fn inspect(&self, user: &User<'_>, head: Head, receipts: bool) -> Result<bool> {
        let id = head.scope.archive;
        let pinned = match self.store.call(move |v| v.pin(id)).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match pinned {
            Some(pin) => self.stream(user, head, pin, receipts).await,
            None => self.discover(head).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        pin::pin,
        sync::atomic::{AtomicUsize, Ordering::Relaxed},
    };
    use tokio::sync::Notify;

    /// Block the first window without sleeping. Later jobs must not start
    /// until one of the original futures completes.
    #[tokio::test]
    async fn bounded_borrowed_work_preserves_pending_results() {
        let started = AtomicUsize::new(0);
        let gate = Notify::new();
        let items: Vec<_> = (0..IN_FLIGHT * 3).collect();
        let mut task = pin!(overlap(&items, |item| async {
            let index = started.fetch_add(1, Relaxed);
            if index < IN_FLIGHT {
                gate.notified().await;
            }
            Ok(*item == 1)
        }));
        assert!(futures_util::poll!(&mut task).is_pending());
        assert_eq!(started.load(Relaxed), IN_FLIGHT);
        gate.notify_waiters();
        assert!(matches!(task.await, Ok(true)));
        assert_eq!(started.load(Relaxed), items.len());
    }

    /// A lock error cancels the rest of the window and cannot admit a new one.
    #[tokio::test]
    async fn lock_cancels_in_flight_work() {
        struct Live<'a>(&'a AtomicUsize);
        impl Drop for Live<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Relaxed);
            }
        }
        let live = AtomicUsize::new(0);
        let started = AtomicUsize::new(0);
        let items = [0; IN_FLIGHT + 1];
        let result = overlap(&items, |_| async {
            let index = started.fetch_add(1, Relaxed);
            live.fetch_add(1, Relaxed);
            let _guard = Live(&live);
            if index == IN_FLIGHT - 1 {
                return Err(Error::Locked);
            }
            std::future::pending::<Result<bool>>().await
        })
        .await;
        assert!(matches!(result, Err(Error::Locked)));
        assert_eq!(started.load(Relaxed), IN_FLIGHT);
        assert_eq!(live.load(Relaxed), 0);
    }
}
