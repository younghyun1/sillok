//! Fair per-archive budgets. At most one delivery and one upload per stream per round.

use crate::{
    error::{Error, Result},
    session::Active,
    store::crypto,
};
use jiff::Timestamp;
use sillok::vault::replica::{advance::NextEpoch, keys::Pinned, outbox::Route};
use sillok_link::client::User;
use sillok_wire::{directory::Head, transfer::Range};

impl Active {
    /// Reconcile authenticated epochs in order. A stream generation change requires a recovery decision.
    pub(crate) async fn stream(
        &self,
        user: &User<'_>,
        head: Head,
        mut pin: Pinned,
        receipts: bool,
    ) -> Result<bool> {
        let id = pin.scope.archive;
        if !head.accepted
            || head.scope.stream != pin.scope.stream
            || head.scope.archive != id
            || head.cursor.position < pin.cursor.position
            || head.after > pin.cursor.position
            || head.scope.epoch < pin.scope.epoch
        {
            return Err(Error::Integrity);
        }
        if head.cursor.generation != pin.cursor.generation {
            let updated = match self.restore(user, pin, head).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            pin = updated;
        }
        if head.scope.epoch > pin.scope.epoch {
            let admission = match user.admission(head.scope.stream, pin.scope.epoch + 1).await {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let boundary = admission.membership.roster.position;
            if boundary > head.cursor.position || boundary < pin.cursor.position {
                return Err(Error::Integrity);
            }
            if boundary > pin.cursor.position {
                let updated = match self.download(user, pin, boundary).await {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                pin = updated;
                if pin.cursor.position < boundary {
                    return Ok(true);
                }
            }
            let prior = match self.store.call(move |vault| vault.roster(pin.scope)).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let (signer, actor) = (self.signer.clone(), self.actor);
            let change =
                match crypto(move || NextEpoch::verify(pin, &prior, admission, actor, &signer))
                    .await
                {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
            let updated = match self
                .store
                .call(move |vault| vault.advance(change, Timestamp::now()))
                .await
            {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            pin = updated;
            if pin.scope.epoch < head.scope.epoch {
                return Ok(true);
            }
        }
        if pin.scope != head.scope || pin.pin != head.pin || pin.role != head.role {
            return Err(Error::Integrity);
        }
        let download = pin.cursor.position < head.cursor.position;
        if download {
            let updated = match self.download(user, pin, head.cursor.position).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            pin = updated;
        }
        if download || receipts || head.acknowledged < pin.cursor.position {
            match self.acknowledge(user, pin).await {
                Ok(()) => {}
                Err(error) => return Err(error),
            }
        }
        if pin.cursor.position < head.cursor.position {
            return Ok(true);
        }
        if head.blocked {
            return Ok(false);
        }
        self.upload(user, pin).await
    }

    /// A receipt hint can refresh its summary even when the archive has no data work.
    pub(super) async fn acknowledge(&self, user: &User<'_>, pin: Pinned) -> Result<()> {
        let state = match user.acknowledge(pin.scope.stream, pin.cursor).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        self.store
            .call(move |vault| vault.acknowledged(pin, state, now()))
            .await
    }

    /// Before any upload, compare all permitted positions to the signed restoration and local receipts.
    async fn restore(&self, user: &User<'_>, pin: Pinned, head: Head) -> Result<Pinned> {
        let stream = pin.scope.stream;
        let proof = match user.recovery(stream).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut review = match self
            .store
            .call(move |vault| vault.review(pin, head, proof))
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        while let Some(range) = review.range() {
            let page = match user.download(stream, range).await {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let next = match self
                .store
                .call(move |vault| vault.compare_page(review, page))
                .await
            {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            review = next;
        }
        self.store
            .call(move |vault| vault.resume_generation(review))
            .await
    }

    /// Pull through an immutable head. A concurrent append will deliver another hint.
    async fn download(&self, user: &User<'_>, pin: Pinned, through: i64) -> Result<Pinned> {
        let range = Range {
            generation: pin.cursor.generation,
            after: pin.cursor.position,
            through: Some(through),
        };
        let page = match user.download(pin.scope.stream, range).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let work = match self
            .store
            .call(move |vault| vault.incoming_page(pin, page))
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let checked = match crypto(move || work.verify()).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        self.store
            .call(move |vault| vault.receive(checked, Timestamp::now()))
            .await
    }

    /// Upload only sealed objects whose batch signature and ciphertext are already durable.
    async fn upload(&self, user: &User<'_>, pin: Pinned) -> Result<bool> {
        let id = pin.scope.archive;
        let forwarded = match self
            .store
            .call(move |vault| vault.forward(id, pin.cursor.generation))
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if let Some((request, sent)) = forwarded {
            let reply = match user.upload(&request).await {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            match self
                .store
                .call(move |v| v.accepted(sent, reply, now()))
                .await
            {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            return Ok(true);
        }
        let work = match self
            .store
            .call(move |vault| vault.outgoing(id, Route::Service))
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Some(work) = work else {
            return Ok(false);
        };
        let device = self.signer.clone();
        let batch = match crypto(move || work.seal(&device)).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let (request, sent) = match self
            .store
            .call(move |vault| vault.stage(batch, Route::Service))
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let reply = match user.upload(&request).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        drop(request);
        match self
            .store
            .call(move |vault| vault.accepted(sent, reply, now()))
            .await
        {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(true)
    }
}

fn now() -> i64 {
    Timestamp::now().as_millisecond()
}
