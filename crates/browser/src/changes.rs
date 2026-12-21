//! Cursor-pinned page verification and upload idempotency on the same vault used by native clients.
use crate::{
    bindings::decode,
    error::{Error, Result},
    flow::{Flow, Next},
    local::encode,
};
use jiff::Timestamp;
use sillok::vault::{
    profile::Vault,
    replica::{advance::NextEpoch, keys::Pinned, outbox::Route, review::Review, seal::Sent},
};
use sillok_wire::{
    OBJECT_LIMIT, PAGE_LIMIT,
    directory::{Admission, Head},
    download::Download,
    transfer::Range,
};

pub(crate) enum Page {
    Restore(Head, Pinned),
    Compare(uuid::Uuid, Box<Review>),
    Epoch(Head, Pinned),
    Receive(Pinned, i64, bool),
    Acknowledged(Pinned),
    Sent(Sent),
}

impl Flow {
    /// Verify one bounded page at a time before returning to normal download and upload scheduling.
    fn restore(&mut self, vault: &mut Vault, id: uuid::Uuid, review: Review) -> Result<String> {
        if let Some(range) = review.range() {
            let Some(through) = range.through else {
                return Err(Error::Trust);
            };
            let path = format!(
                "streams/{id}/changes?generation={}&after={}&through={through}",
                range.generation, range.after
            );
            return self.get(
                &path,
                OBJECT_LIMIT,
                Next::Changes(Page::Compare(id, Box::new(review))),
            );
        }
        match vault.resume_generation(review) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        self.round.more = true;
        self.next(vault)
    }

    /// Ask for the exact authorized prefix, even if the server head moves during a download.
    pub fn download(&mut self, pin: Pinned, through: i64, boundary: bool) -> Result<String> {
        let path = format!(
            "streams/{}/changes?generation={}&after={}&through={through}",
            pin.scope.stream, pin.cursor.generation, pin.cursor.position
        );
        self.get(
            &path,
            OBJECT_LIMIT,
            Next::Changes(Page::Receive(pin, through, boundary)),
        )
    }

    /// The stage call stores the exact proof and ciphertext that will be reused on retry.
    pub fn upload(&mut self, vault: &mut Vault, pin: Pinned) -> Result<Option<String>> {
        let outgoing = match vault.outgoing(pin.scope.archive, Route::Service) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let Some(work) = outgoing else {
            return Ok(None);
        };
        let upload = match work.seal(vault.signer()) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let (request, sent) = match vault.stage(upload, Route::Service) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let body = match encode(&request) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let large = body.len() > PAGE_LIMIT;
        match request.batch.validate(body.len(), large) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let kind = if large { "object" } else { "changes" };
        let path = format!("streams/{}/{kind}", pin.scope.stream);
        let result = match self.issue(
            &path,
            "POST",
            Some(&body),
            32768,
            Next::Changes(Page::Sent(sent)),
        ) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Some(result))
    }

    /// Never install the next epoch until all changes under the previous keys have been consumed.
    pub fn changes(&mut self, vault: &mut Vault, step: Page, body: &str) -> Result<String> {
        let now = Timestamp::now();
        match step {
            Page::Restore(head, pin) => {
                let proof = match decode(body) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                let review = match vault.review(pin, head, proof) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                return self.restore(vault, head.scope.stream, review);
            }
            Page::Compare(id, review) => {
                let range = match review.range() {
                    Some(range) => range,
                    None => return Err(Error::Trust),
                };
                let page = match Download::decode(body.as_bytes(), range) {
                    Ok(value) => value,
                    Err(_) => return Err(Error::Form("history_format")),
                };
                let review = match vault.compare_page(*review, page) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                return self.restore(vault, id, review);
            }
            Page::Epoch(head, pin) => {
                let entry: Admission = match decode(body) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                let position = entry.membership.roster.position;
                if position > head.cursor.position || position < pin.cursor.position {
                    return Err(Error::Trust);
                }
                if position > pin.cursor.position {
                    return self.download(pin, position, true);
                }
                let prior = match vault.roster(pin.scope) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                let verified =
                    match NextEpoch::verify(pin, &prior, entry, vault.account(), vault.signer()) {
                        Ok(value) => value,
                        Err(error) => return Err(error.into()),
                    };
                match vault.advance(verified, now) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                self.round.more = true;
            }
            Page::Receive(pin, through, boundary) => {
                let range = Range {
                    generation: pin.cursor.generation,
                    after: pin.cursor.position,
                    through: Some(through),
                };
                let page = match Download::decode(body.as_bytes(), range) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                let incoming = match vault.incoming_page(pin, page) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                let checked = match incoming.verify() {
                    Ok(value) => value,
                    Err(_) => return Err(Error::Form("history_proof")),
                };
                let updated = match vault.receive_browser(checked, now, self.round.work.as_ref()) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                self.round.more |= boundary || updated.cursor.position < through;
                if !boundary {
                    return self.acknowledge(updated);
                }
            }
            Page::Acknowledged(pin) => {
                let reply = match decode(body) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                match vault.acknowledged(pin, reply, now.as_millisecond()) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                let work = match vault.pending() {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                self.round.more |= !self.round.blocked && work.is_some();
            }
            Page::Sent(sent) => {
                let reply = match decode(body) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                match vault.accepted(sent, reply, now.as_millisecond()) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                self.round.more = true;
            }
        }
        self.next(vault)
    }
}
