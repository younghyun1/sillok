//! Fair, one-page rounds bound storage and give local commands a turn between network operations.
use crate::{
    admission::Grant,
    bindings::decode,
    changes::Page,
    error::{Error, Result},
    flow::{Flow, Next, done},
};
use jiff::Timestamp;
use sillok::{
    local::network::Response,
    vault::{
        profile::Vault,
        replica::{keys::Pinned, outbox::Route},
    },
};
use sillok_wire::directory::{Head, validate};
use uuid::Uuid;

#[derive(Default)]
pub(crate) struct Round {
    pub more: bool,
    pub receipts: bool,
    pub blocked: bool,
    pub active: Option<Uuid>,
    pub work: Option<Head>,
    remaining: std::vec::IntoIter<Head>,
    held: Option<&'static str>,
}

impl Round {
    /// Catch-up requests also collect peer receipts. A normal round acknowledges only progress.
    pub fn new(receipts: bool) -> Self {
        Self {
            receipts,
            ..Self::default()
        }
    }
}

impl Flow {
    /// Only process withdrawals after successfully verifying a complete list of authorized streams.
    pub fn heads(&mut self, vault: &mut Vault, body: &str) -> Result<String> {
        let mut heads: Vec<Head> = match decode(body) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match validate(&heads) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let streams: Vec<_> = heads.iter().map(|h| h.scope.stream).collect();
        let blocked = match vault.reconcile(&streams, Timestamp::now()) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        heads.retain(|head| !blocked.contains(&head.scope.archive));
        self.round.work = heads
            .iter()
            .find(|h| h.scope.archive == vault.work())
            .copied();
        self.round.remaining = heads.into_iter();
        self.next(vault)
    }

    /// Give unrelated archives progress if a response for this one does not verify.
    pub fn hold(&mut self, vault: &mut Vault, code: &'static str) -> Result<String> {
        match self.finish_one(vault, Some(code)) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        self.round.held = Some(code);
        self.next(vault)
    }

    /// Clear an old transient error only after the stream has been verified again.
    fn finish_one(&mut self, vault: &mut Vault, error: Option<&'static str>) -> Result<()> {
        if let Some(id) = self.round.active.take() {
            let error = if self.round.blocked {
                Some("remove_revoked_devices")
            } else {
                error
            };
            match vault.sync_error(id, Route::Service, error) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }

    /// Advance to the next independent stream without recursing for each up-to-date archive.
    pub fn next(&mut self, vault: &mut Vault) -> Result<String> {
        match self.finish_one(vault, None) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        while let Some(head) = self.round.remaining.next() {
            self.round.active = Some(head.scope.archive);
            self.round.blocked = head.blocked;
            match self.one(vault, head) {
                Ok(Some(request)) => return Ok(request),
                Ok(None) => match self.finish_one(vault, None) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                },
                Err(failure) => {
                    let code = failure.hold_code();
                    match self.finish_one(vault, Some(code)) {
                        Ok(_) => {}
                        Err(error) => return Err(error),
                    }
                    self.round.held = Some(code);
                }
            }
        }
        match vault.connected(true, self.round.held) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        done(Response::Done, self.round.more)
    }

    /// Choose discovery, membership transition, catch-up, receipt or upload in that order.
    fn one(&mut self, vault: &mut Vault, head: Head) -> Result<Option<String>> {
        let pin = match vault.pin(head.scope.archive) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let Some(pin) = pin else {
            let step = Grant::Discover(head, None);
            let request =
                match self.epoch(head.scope.stream, head.joined, Next::Grant(Box::new(step))) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
            return Ok(Some(request));
        };
        if !head.accepted
            || head.scope.stream != pin.scope.stream
            || head.scope.archive != pin.scope.archive
            || head.cursor.position < pin.cursor.position
            || head.after > pin.cursor.position
            || head.scope.epoch < pin.scope.epoch
        {
            return Err(Error::Trust);
        }
        if head.cursor.generation != pin.cursor.generation {
            let path = format!("streams/{}/recovery", head.scope.stream);
            let request = match self.get(&path, 65536, Next::Changes(Page::Restore(head, pin))) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            return Ok(Some(request));
        }
        if head.scope.epoch > pin.scope.epoch {
            let request = match self.epoch(
                head.scope.stream,
                pin.scope.epoch + 1,
                Next::Changes(Page::Epoch(head, pin)),
            ) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            return Ok(Some(request));
        }
        if pin.scope != head.scope || pin.pin != head.pin || pin.role != head.role {
            return Err(Error::Trust);
        }
        if pin.cursor.position < head.cursor.position {
            let request = match self.download(pin, head.cursor.position, false) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            return Ok(Some(request));
        }
        if self.round.receipts || head.acknowledged < pin.cursor.position {
            let request = match self.acknowledge(pin) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            return Ok(Some(request));
        }
        if head.blocked {
            return Ok(None);
        }
        self.upload(vault, pin)
    }

    /// Acknowledge after publishing the decrypted page and its cursor atomically to IndexedDB.
    pub fn acknowledge(&mut self, pin: Pinned) -> Result<String> {
        let path = format!("streams/{}/ack", pin.scope.stream);
        self.post(
            &path,
            &pin.cursor,
            2048,
            Next::Changes(Page::Acknowledged(pin)),
        )
    }
}
