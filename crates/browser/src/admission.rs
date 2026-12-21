//! Verify a human-approved issuer and signed membership chain before accepting an invitation.
use crate::{
    bindings::decode,
    error::{Error, Result},
    flow::{Flow, Next, done},
};
use jiff::Timestamp;
use sillok::{
    local::network::{Kind, Response},
    vault::{profile::Vault, replica::accept::Enrollment},
};
use sillok_wire::{
    admission::Introduction,
    directory::{Admission, Head, validate},
    membership::{SNAPSHOT_LIMIT, Signed},
};
use uuid::Uuid;

pub(crate) struct Join {
    pub stream: Uuid,
    pub issuer: String,
    pub pin: String,
    pub name: String,
    pub kind: Kind,
}

pub(crate) enum Grant {
    Find(Join),
    Discover(Head, Option<Join>),
    Previous(Box<History>),
    Ready(Enrollment),
}

pub(crate) struct History {
    intro: Introduction,
    accept: Join,
    past: Vec<Signed>,
    bytes: usize,
}

impl Flow {
    /// Discovery is read-only for a new recipient. Only a verified founder can bind directly.
    pub fn grant(&mut self, vault: &mut Vault, request: Grant, body: &str) -> Result<String> {
        match request {
            Grant::Find(join) => {
                let heads: Vec<Head> = match decode(body) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                match validate(&heads) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                let Some(head) = heads.into_iter().find(|h| h.scope.stream == join.stream) else {
                    return Err(Error::Trust);
                };
                let next = Grant::Discover(head, Some(join));
                self.epoch(head.scope.stream, head.joined, Next::Grant(Box::new(next)))
            }
            Grant::Discover(head, accept) => {
                let entry: Admission = match decode(body) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                let roster = &entry.membership.roster;
                if accept.is_none()
                    && head.accepted
                    && head.scope.epoch == 1
                    && roster.owner == vault.device()
                {
                    if roster.parent.is_some() {
                        let created = match vault.cohort(head, &entry.membership) {
                            Ok(value) => value,
                            Err(error) => return Err(error.into()),
                        };
                        self.round.more |= created;
                    } else {
                        match vault.bind(head) {
                            Ok(_) => {}
                            Err(error) => return Err(error.into()),
                        }
                        self.round.more = true;
                    }
                    return self.next(vault);
                }
                let intro = match Introduction::inspect(
                    head,
                    entry,
                    vault.account(),
                    &vault.signer().identity(),
                    Timestamp::now(),
                ) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                let Some(accept) = accept else {
                    match vault.offer(&intro) {
                        Ok(_) => {}
                        Err(error) => return Err(error.into()),
                    }
                    return self.next(vault);
                };
                if intro.fingerprint != accept.issuer
                    || intro.pin != accept.pin
                    || head.joined - head.since > 128
                {
                    return Err(Error::Trust);
                }
                self.enroll(
                    vault,
                    Box::new(History {
                        intro,
                        accept,
                        past: Vec::new(),
                        bytes: 0,
                    }),
                )
            }
            Grant::Previous(mut history) => {
                let entry: Admission = match decode(body) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                let encoded = match serde_json::to_vec(&entry.membership) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                history.bytes = history.bytes.saturating_add(encoded.len());
                if history.bytes > SNAPSHOT_LIMIT {
                    return Err(Error::Limit);
                }
                history.past.push(entry.membership);
                self.enroll(vault, history)
            }
            Grant::Ready(enrollment) => {
                match decode::<()>(body) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                match vault.join(enrollment, Timestamp::now()) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                done(Response::Done, true)
            }
        }
    }

    /// Fetch only the authorized epochs, then validate the complete chain before sending acceptance.
    fn enroll(&mut self, vault: &mut Vault, history: Box<History>) -> Result<String> {
        let head = history.intro.head;
        if history.past.len() < (head.joined - head.since) as usize {
            let epoch = head.since + history.past.len() as i64;
            return self.epoch(
                head.scope.stream,
                epoch,
                Next::Grant(Box::new(Grant::Previous(history))),
            );
        }
        let join = history.accept;
        let granted = match history.intro.open(
            vault.signer(),
            &join.issuer,
            &join.pin,
            history.past,
            Timestamp::now(),
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let enrollment = Enrollment {
            name: join.name,
            kind: join.kind,
            granted,
        };
        match vault.check_enrollment(&enrollment) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        if head.accepted {
            match vault.join(enrollment, Timestamp::now()) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            return done(Response::Done, true);
        }
        let acceptance = match crate::local::encode(&enrollment.granted.request) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        self.issue(
            "invitations/accept",
            "POST",
            Some(&acceptance),
            256,
            Next::Grant(Box::new(Grant::Ready(enrollment))),
        )
    }
}
