//! Validate key distributions against a previously authenticated roster.

use crate::{
    Error, Result,
    membership::{Rotation, Signed, digest},
};
use jiff::Timestamp;
use sillok_core::policy::History;
use std::collections::BTreeSet;
use uuid::Uuid;

impl Rotation {
    /// A recipient never inherits another device's history. An owner cannot delegate missing keys.
    pub fn verify(&self, prior: &Signed, actor: Uuid, head: i64, now: Timestamp) -> Result<()> {
        match self.membership.successor(prior, actor, head) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let current = &self.membership.roster;
        let before = &prior.roster;
        let owner = match before.member(actor, current.owner) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let cohort = current.scope.stream != before.scope.stream;
        if current.changed_ms.abs_diff(now.as_millisecond()) > 300_000
            || self.grants.len() != current.members.len()
        {
            return Err(Error::Scope);
        }
        let mut baseline = false;
        let mut seen = BTreeSet::new();
        for grant in &self.grants {
            let inv = &grant.invitation;
            let recipient = match current.member(inv.account, inv.device) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if !seen.insert(inv.device)
                || inv.role != recipient.role
                || inv.previous != before.scope
                || inv.next != current.scope
                || inv.owner != current.owner
                || inv.history == History::New && !cohort
            {
                return Err(Error::Scope);
            }
            match grant.verify(
                &owner.identity,
                inv.account,
                &recipient.identity,
                &current.previous,
                now,
            ) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            if cohort {
                if inv.history != History::New || recipient.since != 1 || recipient.after != 0 {
                    return Err(Error::Scope);
                }
                continue;
            }
            match before.member(inv.account, inv.device) {
                Ok(old) => {
                    if old.identity != recipient.identity
                        || recipient.since != old.since
                        || recipient.after != old.after
                        || inv.history != History::Current
                    {
                        return Err(Error::Scope);
                    }
                }
                Err(_) => match inv.history {
                    History::Current
                        if recipient.since == current.scope.epoch && recipient.after == head =>
                    {
                        baseline = true
                    }
                    History::Full
                        if owner.since == 1 && recipient.since == 1 && recipient.after == 0 => {}
                    _ => return Err(Error::Scope),
                },
            }
        }
        match (&self.snapshot, current.baseline, baseline) {
            (Some(sealed), Some(hash), true) => {
                let found = match digest(sealed) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                if found != hash {
                    return Err(Error::Authentication);
                }
            }
            (None, None, false) => {}
            _ => return Err(Error::Scope),
        }
        Ok(())
    }
}
