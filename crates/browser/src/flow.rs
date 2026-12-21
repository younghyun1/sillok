//! I/O-independent continuations. JavaScript fetches only paths chosen by the worker.
use crate::{
    admission::Grant,
    bindings::decode,
    changes::Page,
    error::{Error, Result},
    local::encode,
    round::Round,
    service::Account,
};
use serde::Serialize;
use sillok::{
    local::network::{Control, Response},
    vault::profile::Vault,
};
use sillok_wire::{authorization::Pending, membership::SNAPSHOT_LIMIT};

/// Maximum response lengths travel with requests. A matching continuation consumes a single reply.
#[derive(Serialize)]
struct Request<'a> {
    path: &'a str,
    method: &'static str,
    body: Option<&'a str>,
    limit: usize,
    /// Local-only counters from the last committed cursor. No task content crosses the UI boundary.
    #[serde(skip_serializing_if = "Option::is_none")]
    progress: Option<(uuid::Uuid, i64, i64)>,
}

#[derive(Serialize)]
struct Finished {
    value: Response,
    more: bool,
}

pub(crate) enum Next {
    Account(Account),
    Grant(Box<Grant>),
    Changes(Page),
    Heads,
}

#[derive(Default)]
pub(crate) struct Flow {
    pub login: Option<Pending>,
    pub round: Round,
    waiting: Option<(Next, usize)>,
}

impl Flow {
    /// Network cancellation preserves the encrypted outbox and the last durable cursor.
    pub fn drive(
        &mut self,
        vault: &mut Vault,
        kind: &str,
        body: &str,
        origin: &str,
    ) -> Result<String> {
        if kind == "cancel" {
            self.waiting = None;
            self.round = Round::default();
            return done(Response::Done, false);
        }
        if origin.len() > 512 || !origin.starts_with("https://") {
            return Err(Error::Invalid);
        }
        if kind == "reply" {
            let Some((step, limit)) = self.waiting.take() else {
                return Err(Error::Invalid);
            };
            if body.len() > limit {
                return Err(Error::Limit);
            }
            let outcome = match step {
                Next::Account(account) => self.account(vault, account, body, origin),
                Next::Grant(grant) => self.grant(vault, *grant, body),
                Next::Changes(page) => self.changes(vault, page, body),
                Next::Heads => self.heads(vault, body),
            };
            return match outcome {
                Err(error) if self.round.active.is_some() => self.hold(vault, error.hold_code()),
                other => other,
            };
        }
        if body.len() > 32 * 1024 || self.waiting.is_some() {
            return Err(Error::Invalid);
        }
        match vault.check_origin(origin, false) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match kind {
            "begin" | "exchange" | "renew" => self.auth(vault, kind, body, origin),
            "control" => {
                let access = match vault.credentials() {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                if access.is_none_or(|c| c.origin != origin || c.strict) {
                    return Err(Error::Login);
                }
                let control: Control = match decode(body) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                if matches!(control, Control::Sync | Control::CatchUp) {
                    self.round = Round::new(matches!(control, Control::CatchUp));
                    self.get("streams", 256 * 1024, Next::Heads)
                } else {
                    self.start(vault, control)
                }
            }
            _ => Err(Error::Invalid),
        }
    }

    /// Set the continuation only after successfully encoding the request.
    pub fn issue(
        &mut self,
        path: &str,
        method: &'static str,
        body: Option<&str>,
        limit: usize,
        next: Next,
    ) -> Result<String> {
        if limit > SNAPSHOT_LIMIT + 2 * 1024 * 1024 || self.waiting.is_some() {
            return Err(Error::Limit);
        }
        let progress = match &next {
            Next::Changes(Page::Receive(pin, through, _)) => {
                Some((pin.scope.archive, pin.cursor.position, *through))
            }
            _ => None,
        };
        let result = match encode(&Request {
            progress,
            path,
            method,
            body,
            limit,
        }) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        self.waiting = Some((next, limit));
        Ok(result)
    }

    /// No request secrets are put in URLs.
    pub fn get(&mut self, path: &str, limit: usize, next: Next) -> Result<String> {
        self.issue(path, "GET", None, limit, next)
    }

    /// Encode signed objects exactly once without a JavaScript number conversion.
    pub fn post(
        &mut self,
        path: &str,
        value: &impl Serialize,
        limit: usize,
        next: Next,
    ) -> Result<String> {
        let body = match encode(value) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        self.issue(path, "POST", Some(&body), limit, next)
    }

    /// Bound admission to one roster and snapshot at a time.
    pub fn epoch(&mut self, stream: uuid::Uuid, epoch: i64, next: Next) -> Result<String> {
        self.get(
            &format!("streams/{stream}/epochs/{epoch}"),
            SNAPSHOT_LIMIT + 2 * 1024 * 1024,
            next,
        )
    }
}

/// More work is signaled only when a round made progress.
pub(crate) fn done(value: Response, more: bool) -> Result<String> {
    encode(&Finished { value, more })
}
