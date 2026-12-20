//! Device-specific encrypted grants. Checkpoint pinning and owner authorization precede key installation.

use crate::{
    Error, Result, VERSION,
    box_key::{Key, bytes},
    device::{Device, Identity, Proof},
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sillok_core::policy::{History, Role, Scope};
use uuid::Uuid;
use zeroize::Zeroizing;

/// No bearer link contains a decryption key.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Invitation {
    pub id: Uuid,
    pub account: Uuid,
    pub device: Uuid,
    pub fingerprint: String,
    pub owner: Uuid,
    pub role: Role,
    pub history: History,
    pub previous: Scope,
    pub next: Scope,
    pub expires: Timestamp,
    pub previous_head: [u8; 32],
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    pub version: u16,
    pub invitation: Invitation,
    #[serde(with = "bytes")]
    pub packet: Vec<u8>,
    pub proof: Proof,
}

/// Key bytes only exist inside zeroizing buffers or owned keys.
pub struct Keys {
    pub current: Key,
    pub previous: Vec<(i64, Key)>,
}

impl Grant {
    /// Distribute only explicitly authorized historical epochs, ordered by epoch.
    pub fn create(
        invitation: Invitation,
        owner: &Device,
        recipient: &Identity,
        current: &Key,
        past: &[(i64, &Key)],
    ) -> Result<Self> {
        match invitation
            .history
            .check(invitation.previous, invitation.next, past.len())
        {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let fingerprint = match recipient.fingerprint() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if invitation.owner != owner.id
            || invitation.device != recipient.device
            || fingerprint != invitation.fingerprint
            || invitation.account.is_nil()
            || invitation.id.is_nil()
            || past.len() > 128
        {
            return Err(Error::Scope);
        }
        let mut packet = Zeroizing::new(Vec::with_capacity(32 + past.len() * 40));
        packet.extend_from_slice(current.expose());
        let mut prev = 0;
        for (epoch, key) in past {
            if *epoch <= prev || *epoch >= invitation.next.epoch {
                return Err(Error::Scope);
            }
            prev = *epoch;
            packet.extend_from_slice(&epoch.to_be_bytes());
            packet.extend_from_slice(key.expose());
        }
        let address = match recipient.recipient() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let packet = match age::encrypt(&address, &packet) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let proof = match owner.attest(
            "grant",
            &(VERSION, &invitation, blake3::hash(&packet).as_bytes()),
        ) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self {
            version: VERSION,
            invitation,
            packet,
            proof,
        })
    }

    /// Authenticate against the owner pin and the independent head known before this invitation.
    pub fn verify(
        &self,
        owner: &Identity,
        account: Uuid,
        recipient: &Identity,
        head: &[u8; 32],
        now: Timestamp,
    ) -> Result<()> {
        if self.invitation.expires <= now {
            return Err(Error::Scope);
        }
        self.authenticate(owner, account, recipient, head)
    }

    fn authenticate(
        &self,
        owner: &Identity,
        account: Uuid,
        recipient: &Identity,
        head: &[u8; 32],
    ) -> Result<()> {
        let inv = &self.invitation;
        if self.version != VERSION || self.packet.len() > 16384 {
            return Err(Error::Version);
        }
        let fingerprint = match recipient.fingerprint() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if inv.owner != owner.device
            || inv.account != account
            || inv.device != recipient.device
            || inv.fingerprint != fingerprint
            || inv.previous_head != *head
        {
            return Err(Error::Scope);
        }
        owner.verify_proof(
            "grant",
            &(self.version, inv, blake3::hash(&self.packet).as_bytes()),
            &self.proof,
        )
    }

    /// Check history policy after authenticated decryption. Commitment and redemption are transactional in the caller.
    pub fn open(
        &self,
        owner: &Identity,
        account: Uuid,
        recipient: &Device,
        head: &[u8; 32],
        now: Timestamp,
    ) -> Result<Keys> {
        match self.verify(owner, account, &recipient.identity(), head, now) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        self.decrypt(recipient)
    }

    /// Already admitted members may be offline beyond invitation expiry. Authenticate signed continuity
    /// and the unchanged recipient identity before opening a later key packet.
    pub fn rotate(
        &self,
        prior: &crate::membership::Signed,
        next: &crate::membership::Signed,
        issuer: Uuid,
        account: Uuid,
        recipient: &Device,
    ) -> Result<Key> {
        let current = &next.roster;
        match next.successor(prior, issuer, current.position) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let before = match prior.roster.member(account, recipient.id) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let after = match current.member(account, recipient.id) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let owner = match prior.roster.member(issuer, current.owner) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let invitation = &self.invitation;
        if before.identity != after.identity
            || after.identity != recipient.identity()
            || before.after != after.after
            || before.since != after.since
            || invitation.next != current.scope
            || invitation.previous != prior.roster.scope
            || invitation.role != after.role
            || invitation.history != History::Current
        {
            return Err(Error::Scope);
        }
        match self.authenticate(&owner.identity, account, &after.identity, &current.previous) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let keys = match self.decrypt(recipient) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(keys.current)
    }

    fn decrypt(&self, recipient: &Device) -> Result<Keys> {
        let data = match recipient.receive(&self.packet) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let (current, rest) = match data.split_at_checked(32) {
            Some(value) if value.1.len() % 40 == 0 && value.1.len() <= 128 * 40 => value,
            _ => return Err(Error::Invalid),
        };
        let inv = &self.invitation;
        match inv.history.check(inv.previous, inv.next, rest.len() / 40) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let current = match Key::read(current) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut previous = Vec::with_capacity(rest.len() / 40);
        let mut prev = 0;
        for record in rest.as_chunks::<40>().0 {
            let (index, key) = record.split_at(8);
            let epoch = match <[u8; 8]>::try_from(index) {
                Ok(value) => i64::from_be_bytes(value),
                Err(_) => return Err(Error::Invalid),
            };
            if epoch <= prev || epoch >= inv.next.epoch {
                return Err(Error::Scope);
            }
            prev = epoch;
            let key = match Key::read(key) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            previous.push((epoch, key));
        }
        Ok(Keys { current, previous })
    }
}
