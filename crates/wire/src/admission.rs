//! Validate an invitation independently of the service, before the user approves its history boundary.

use crate::{
    Error, Result,
    baseline::Baseline,
    box_key::Key,
    device::{Device, Identity},
    directory::{Accept, Admission, Head},
    membership::{Signed, digest},
};
use data_encoding::BASE64URL_NOPAD;
use jiff::Timestamp;
use sillok_core::policy::{History, Scope};
use uuid::Uuid;

pub struct Introduction {
    pub head: Head,
    pub admission: Admission,
    pub fingerprint: String,
    pub pin: String,
}

/// Full-history requests load only the preceding public rosters, never other recipients' packets.
pub struct Granted {
    pub head: Head,
    pub request: Accept,
    pub history: History,
    pub epochs: Vec<(Signed, Key)>,
    pub baseline: Option<Baseline>,
    pub issuer: Uuid,
}

impl Introduction {
    /// Authenticate a public offer. The caller must compare both pins outside the service.
    pub fn inspect(
        head: Head,
        admission: Admission,
        account: Uuid,
        identity: &Identity,
        now: Timestamp,
    ) -> Result<Self> {
        let signed = &admission.membership;
        let roster = &signed.roster;
        let issuer = &admission.issuer.identity;
        match signed.verify(issuer) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let member = match roster.member(account, identity.device) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let pin = match signed.pin() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let grant = match &admission.grant {
            Some(value) => value,
            None => return Err(Error::Scope),
        };
        let invite = &grant.invitation;
        if head.cursor.generation.is_nil()
            || head.cursor.position < roster.position
            || head.since < 1
            || head.since > head.joined
            || head.joined > head.scope.epoch
            || roster.scope
                != (Scope {
                    epoch: head.joined,
                    ..head.scope
                })
            || (head.joined == head.scope.epoch && (head.pin != pin || member.role != head.role))
            || invite.role != member.role
            || member.identity != *identity
            || member.since != head.since
            || member.after != head.after
            || invite.next != roster.scope
            || Some(invite.previous) != roster.parent
            || invite.owner != roster.owner
        {
            return Err(Error::Scope);
        }
        match grant.verify(issuer, account, identity, &roster.previous, now) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match invite.history {
            History::Full if head.since == 1 && head.after == 0 && head.joined > 1 => {}
            History::New if head.joined == 1 && head.after == 0 && roster.baseline.is_none() => {}
            History::Current
                if head.since == head.joined
                    && head.after == roster.position
                    && roster.baseline.is_some() => {}
            _ => return Err(Error::Scope),
        }
        let fingerprint = match issuer.fingerprint() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self {
            head,
            admission,
            fingerprint,
            pin: BASE64URL_NOPAD.encode(&pin),
        })
    }

    /// Require both independently verified values and every explicitly granted historical key.
    pub fn open(
        self,
        recipient: &Device,
        approval: &str,
        pin: &str,
        past: Vec<Signed>,
        now: Timestamp,
    ) -> Result<Granted> {
        if self.fingerprint != approval || self.pin != pin {
            return Err(Error::Authentication);
        }
        let Admission {
            membership,
            issuer,
            grant,
            snapshot,
        } = self.admission;
        let grant = match grant {
            Some(value) => value,
            None => return Err(Error::Scope),
        };
        let inv = &grant.invitation;
        let r = &membership.roster;
        let keys = match grant.open(&issuer.identity, inv.account, recipient, &r.previous, now) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if keys.previous.len() != past.len()
            || past.len() > 128
            || inv.history == History::Full && past.len() as i64 + 1 != r.scope.epoch
        {
            return Err(Error::Scope);
        }
        let baseline = if inv.history == History::Current {
            let data = match snapshot {
                Some(value) => value,
                None => return Err(Error::Scope),
            };
            let hash = match digest(&data) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if r.baseline != Some(hash) {
                return Err(Error::Authentication);
            }
            let values = match data.open(r.scope, issuer.account, &keys.current) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            Some(values)
        } else {
            None
        };
        let mut epochs: Vec<(Signed, Key)> = Vec::with_capacity(past.len() + 1);
        for (signed, (epoch, key)) in past.into_iter().zip(keys.previous) {
            if epoch != epochs.len() as i64 + 1
                || signed.roster.scope != (Scope { epoch, ..r.scope })
            {
                return Err(Error::Scope);
            }
            match epochs.last() {
                Some((prior, _)) => match chain(&signed, prior) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                },
                None => {
                    let member = match owner(&signed, signed.roster.owner) {
                        Ok(value) => value,
                        Err(error) => return Err(error),
                    };
                    match signed.verify(&member.identity) {
                        Ok(_) => {}
                        Err(error) => return Err(error),
                    }
                    if signed.roster.parent.is_none() {
                        match signed.genesis(member.account, &member.identity) {
                            Ok(_) => {}
                            Err(error) => return Err(error),
                        }
                    } else if member.role != sillok_core::policy::Role::Owner
                        || signed.roster.position != 0
                    {
                        return Err(Error::Scope);
                    }
                }
            }
            epochs.push((signed, key));
        }
        if let Some((prior, _)) = epochs.last() {
            match membership.successor(prior, issuer.account, r.position) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        epochs.push((membership, keys.current));
        let request = Accept {
            id: inv.id,
            scope: self.head.scope,
            pin: self.head.pin,
        };
        Ok(Granted {
            head: self.head,
            request,
            history: inv.history,
            epochs,
            baseline,
            issuer: issuer.account,
        })
    }
}

fn owner(doc: &Signed, device: Uuid) -> Result<&crate::membership::Member> {
    match doc
        .roster
        .members
        .iter()
        .find(|m| m.identity.device == device)
    {
        Some(member) => Ok(member),
        None => Err(Error::Scope),
    }
}

/// Each signature must come from a full owner of the preceding membership.
fn chain(doc: &Signed, prior: &Signed) -> Result<()> {
    let member = match owner(prior, doc.roster.owner) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    doc.successor(prior, member.account, doc.roster.position)
}
