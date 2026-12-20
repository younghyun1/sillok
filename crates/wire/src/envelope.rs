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
    fn aad(&self) -> Result<Vec<u8>> {
        let scope = self.scope;
        let context = match serde_json::to_vec(&(
            "sillok-object",
            self.version,
            self.suite,
            scope.archive,
            scope.stream,
            scope.epoch,
            self.device,
            self.operation,
            self.class,
        )) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(context)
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
        let mut signed = match header.aad() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let payload = match serde_json::to_vec(event) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let payload = Zeroizing::new(payload);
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
        let mut signed = match self.header.aad() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        signed.extend_from_slice(&self.sealed.nonce);
        signed.extend_from_slice(&self.sealed.data);
        identity.check(&signed, &self.signature)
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
        match self.verify(identity, scope, role) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let context = match self.header.aad() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let payload = match key.open(&context, &self.sealed) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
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
