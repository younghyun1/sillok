//! Enrollment, rotation and invitation processing outside the download loop.

use crate::{
    error::{Error, Result},
    session::Active,
    store::crypto,
};
use data_encoding::BASE64URL_NOPAD;
use jiff::Timestamp;
use sillok::{
    local::network::{Kind, Response},
    vault::replica::{accept::Enrollment, sharing::Policy},
};
use sillok_wire::{admission::Introduction, directory::Head};
use uuid::Uuid;

impl Active {
    /// The signed genesis is durable before publication. A lost response is recoverable by pin.
    pub(crate) async fn publish(&self, id: Uuid) -> Result<Response> {
        let root = match self.store.call(move |vault| vault.genesis(id)).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let scope = root.roster.scope;
        let pin = match root.pin() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match self.user().publish(&root).await {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let heads = match self.user().heads().await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let head = match heads.into_iter().find(|h| h.scope == scope && h.pin == pin) {
            Some(value) => value,
            None => return Err(Error::Integrity),
        };
        match self.store.call(move |vault| vault.bind(head)).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(Response::Published {
            scope,
            pin: BASE64URL_NOPAD.encode(&pin),
        })
    }

    /// Newly created streams are either our own interrupted publish, or require explicit approval.
    pub(crate) async fn discover(&self, head: Head) -> Result<bool> {
        if head.accepted && head.scope.epoch == 1 {
            let entry = match self.user().admission(head.scope.stream, 1).await {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if entry.membership.roster.owner == self.signer.id {
                if entry.membership.roster.parent.is_some() {
                    return self
                        .store
                        .call(move |vault| vault.cohort(head, &entry.membership))
                        .await;
                }
                match self.store.call(move |vault| vault.bind(head)).await {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                return Ok(true);
            }
        }
        let intro = match self.introduction(head).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match self.store.call(move |vault| vault.offer(&intro)).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(false)
    }

    async fn introduction(&self, head: Head) -> Result<Introduction> {
        if head.joined < 1 || head.joined > head.scope.epoch {
            return Err(Error::Integrity);
        }
        let admission = match self.user().admission(head.scope.stream, head.joined).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let identity = self.signer.identity();
        let account = self.actor;
        crypto(move || {
            let value = match Introduction::inspect(
                head,
                admission,
                account,
                &identity,
                Timestamp::now(),
            ) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            Ok(value)
        })
        .await
    }

    /// Load at most 128 past credentials, under a separate aggregate memory cap.
    pub(crate) async fn accept(
        &self,
        stream: Uuid,
        fingerprint: String,
        pin: String,
        name: String,
        kind: Kind,
    ) -> Result<Response> {
        let heads = match self.user().heads().await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let head = match heads.into_iter().find(|h| h.scope.stream == stream) {
            Some(value) => value,
            None => return Err(Error::Integrity),
        };
        let intro = match self.introduction(head).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if intro.fingerprint != fingerprint || intro.pin != pin || head.joined - head.since > 128 {
            return Err(Error::Integrity);
        }
        let mut past = Vec::new();
        let mut bytes = 0usize;
        for epoch in head.since..head.joined {
            let entry = match self.user().admission(stream, epoch).await {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let body = match serde_json::to_vec(&entry.membership) {
                Ok(value) => value,
                Err(_) => return Err(Error::Integrity),
            };
            bytes = bytes.saturating_add(body.len());
            if bytes > 16 * 1024 * 1024 {
                return Err(Error::Integrity);
            }
            past.push(entry.membership);
        }
        let device = self.signer.clone();
        let result = crypto(move || {
            let granted = match intro.open(&device, &fingerprint, &pin, past, Timestamp::now()) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            Ok(Enrollment {
                name,
                kind,
                granted,
            })
        })
        .await;
        let enrollment = match result {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let check = self
            .store
            .call(move |vault| {
                match vault.check_enrollment(&enrollment) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                Ok(enrollment)
            })
            .await;
        let enrollment = match check {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if !head.accepted {
            match self.user().accept(&enrollment.granted.request).await {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        match self
            .store
            .call(move |vault| vault.join(enrollment, Timestamp::now()))
            .await
        {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(Response::Done)
    }

    /// Membership changes post a compare-and-swap against the prior pin and cursor.
    pub(crate) async fn rotate(&self, id: Uuid, policy: Policy) -> Result<Response> {
        let change = match self
            .store
            .call(move |vault| vault.change(id, policy, Timestamp::now()))
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let device = self.signer.clone();
        let signed = match crypto(move || change.sign(&device)).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let rotation = match self
            .store
            .call(move |vault| vault.stage_change(signed))
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let scope = rotation.membership.roster.scope;
        let pin = match rotation.membership.pin() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match self.user().rotate(&rotation).await {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(Response::Published {
            scope,
            pin: BASE64URL_NOPAD.encode(&pin),
        })
    }
}
