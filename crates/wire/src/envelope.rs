//! Durable signed objects for both delivery routes. Authenticate routing before deserializing events.

use crate::{
    Error, OBJECT_LIMIT, Result, VERSION,
    box_key::{Ciphertext, Key, bytes},
    device::{Device, Identity},
};
use serde::{Deserialize, Serialize};
use sillok_core::{
    policy::{Class, Role, Scope},
    task::Event,
};
use uuid::Uuid;
use zeroize::Zeroizing;

/// A closed suite identifier prevents optional algorithm negotiation on the data path.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Suite {
    XChaCha20Poly1305Ed25519,
}

/// The relay sees stream scope and signer, never a title, due time or task ID.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Header {
    pub version: u16,
    pub suite: Suite,
    pub scope: Scope,
    pub device: Uuid,
    pub operation: Uuid,
    pub class: Class,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    pub header: Header,
    pub sealed: Ciphertext,
    #[serde(with = "bytes")]
    pub signature: Vec<u8>,
}

impl Header {
    /// An array with fixed field order independent of JSON object maps.
    fn aad(&self, extra: usize) -> Result<Vec<u8>> {
        let scope = self.scope;
        // The header has fixed identifiers. Reserve the following nonce and
        // ciphertext too, so building the signature input takes one allocation.
        let mut context = Vec::with_capacity(256 + extra);
        match serde_json::to_writer(
            &mut context,
            &(
                "sillok-object",
                self.version,
                self.suite,
                scope.archive,
                scope.stream,
                scope.epoch,
                self.device,
                self.operation,
                self.class,
            ),
        ) {
            Ok(()) => Ok(context),
            Err(error) => Err(error.into()),
        }
    }
}

impl Envelope {
    /// Encrypt once and persist the complete result before any network side effect.
    pub fn seal(event: &Event, owner: &Device, key: &Key, scope: Scope) -> Result<Self> {
        if scope.archive != event.archive
            || scope.epoch <= 0
            || scope.stream.is_nil()
            || event.id.is_nil()
        {
            return Err(Error::Scope);
        }
        let header = Header {
            version: VERSION,
            suite: Suite::XChaCha20Poly1305Ed25519,
            scope,
            device: owner.id,
            operation: event.id,
            class: event.change.class(),
        };
        let payload = match serde_json::to_vec(event) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let payload = Zeroizing::new(payload);
        let mut signed = match header.aad(24 + payload.len() + 16) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let sealed = match key.seal(&signed, &payload) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        drop(payload);
        signed.extend_from_slice(&sealed.nonce);
        signed.extend_from_slice(&sealed.data);
        let signature = match owner.sign(&signed) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self {
            header,
            sealed,
            signature,
        })
    }

    /// Authenticate the claimed sender against a previously trusted membership snapshot.
    pub fn verify(&self, identity: &Identity, scope: Scope, role: Role) -> Result<()> {
        match self.verified_context(identity, scope, role) {
            Ok(_) => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// Reuse the authenticated header for opening. The signature covers the
    /// header followed by the nonce and ciphertext in the original byte order.
    fn verified_context(&self, identity: &Identity, scope: Scope, role: Role) -> Result<Vec<u8>> {
        if self.header.version != VERSION {
            return Err(Error::Version);
        }
        if self.header.scope != scope
            || self.header.device != identity.device
            || !role.allows(self.header.class)
        {
            return Err(Error::Scope);
        }
        if self.sealed.data.len() > OBJECT_LIMIT + 16 || self.signature.len() != 64 {
            return Err(Error::Limit);
        }
        let mut signed = match self
            .header
            .aad(self.sealed.nonce.len() + self.sealed.data.len())
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let header_len = signed.len();
        signed.extend_from_slice(&self.sealed.nonce);
        signed.extend_from_slice(&self.sealed.data);
        match identity.check(&signed, &self.signature) {
            Ok(()) => {
                signed.truncate(header_len);
                Ok(signed)
            }
            Err(error) => Err(error),
        }
    }

    /// Validate inner and outer identities and authorization. A reader with the symmetric key cannot forge the author.
    pub fn open(
        &self,
        identity: &Identity,
        author: Uuid,
        scope: Scope,
        role: Role,
        key: &Key,
    ) -> Result<Event> {
        let context = match self.verified_context(identity, scope, role) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let payload = match key.open(&context, &self.sealed) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        drop(context);
        let event: Event = match serde_json::from_slice(&payload) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if event.id != self.header.operation
            || event.author != author
            || event.archive != scope.archive
            || event.change.class() != self.header.class
        {
            return Err(Error::Scope);
        }
        Ok(event)
    }
}
