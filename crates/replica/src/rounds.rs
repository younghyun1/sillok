//! A reconciliation round captures authorized heads once. Lost or stale hints are harmless.

use crate::{
    error::{Error, Result},
    session::Active,
};
use jiff::Timestamp;
use sillok::vault::replica::outbox::Route;
use sillok_link::Error as Link;
use sillok_wire::directory::Head;
use std::collections::BTreeSet;

impl Active {
    /// Continue processing other archives after a per-stream failure, but expose the exact failure state.
    pub(crate) async fn round(&self, receipts: &crate::runtime::Receipts) -> Result<bool> {
        let heads = match self.user().heads().await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match validate(&heads) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let archives: Vec<_> = heads.iter().map(|h| h.scope.stream).collect();
        let bindings = match self
            .store
            .call(move |v| v.reconcile(&archives, Timestamp::now()))
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut more = false;
        for head in heads {
            let id = head.scope.archive;
            if bindings.contains(&id) {
                continue;
            }
            let result = self.one(head, receipts.needs(head.scope.stream)).await;
            match result {
                Ok(pending) => {
                    more |= pending;
                    match self
                        .store
                        .call(move |vault| vault.sync_error(id, Route::Service, None))
                        .await
                    {
                        Ok(_) => {}
                        Err(error) => return Err(error),
                    }
                }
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
                    match self
                        .store
                        .call(move |vault| vault.sync_error(id, Route::Service, Some(code)))
                        .await
                    {
                        Ok(_) => {}
                        Err(error) => return Err(error),
                    }
                }
            }
        }
        Ok(more)
    }

    async fn one(&self, head: Head, receipts: bool) -> Result<bool> {
        let id = head.scope.archive;
        let pinned = match self.store.call(move |v| v.pin(id)).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match pinned {
            Some(pin) => self.stream(head, pin, receipts).await,
            None => self.discover(head).await,
        }
    }
}

/// An incomplete or malformed list can never be used to withdraw a previously visible archive.
fn validate(heads: &[Head]) -> Result<()> {
    let mut ids = BTreeSet::new();
    let mut streams = BTreeSet::new();
    if heads.len() > 256 {
        return Err(Error::Integrity);
    }
    for head in heads {
        if !ids.insert(head.scope.archive)
            || !streams.insert(head.scope.stream)
            || head.scope.epoch < 1
            || head.cursor.position < head.after
            || head.after < 0
            || head.cursor.generation.is_nil()
            || head.joined > head.scope.epoch
            || head.since < 1
            || head.joined < head.since
        {
            return Err(Error::Integrity);
        }
    }
    Ok(())
}
