//! Encrypted, single-parent Git pages. The commit graph is checked against a dual-signed manifest.

use crate::{
    Error, OBJECT_LIMIT, PAGE_LIMIT, Result, VERSION,
    box_key::{Ciphertext, Key},
    device::{Device, Proof},
    membership::{Signed, digest},
    transfer::Upload,
};
use serde::{Deserialize, Serialize};
use sillok_core::{
    policy::{Role, Scope},
    task::Event,
};
use uuid::Uuid;
use zeroize::Zeroizing;

pub const GIT_LIMIT: usize = 3 * 1024 * 1024;

/// Each epoch starts a separate opaque branch. The relay remains the membership authority.
#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u16,
    minimum: u16,
    scope: Scope,
    pin: [u8; 32],
    parent: Option<String>,
    after: i64,
    writer: Uuid,
    digest: [u8; 32],
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    manifest: Manifest,
    proof: Proof,
    upload: Upload,
}

/// The Git object exposes only ciphertext lengths and random nonces.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Object {
    blocks: Vec<Ciphertext>,
}

/// This descriptor is constructed from a private, locally authorized archive.
pub struct Context {
    pub roster: Signed,
    pub account: Uuid,
    pub key: Key,
    pub parent: Option<String>,
    pub after: i64,
}

/// All content is authenticated before being sent to the SQLite writer.
pub struct Opened {
    pub upload: Upload,
    pub events: Vec<Event>,
}

impl Context {
    /// Refuse the shared-list policy even if a caller accidentally passes an inappropriate roster.
    fn check(&self) -> Result<()> {
        if self
            .roster
            .roster
            .members
            .iter()
            .any(|m| m.role != Role::Owner || m.account != self.account)
            || self.parent.as_deref().is_some_and(|p| !valid_id(p))
            || self.after < 0
        {
            return Err(Error::Scope);
        }
        Ok(())
    }

    /// Protect both public routing headers and the inner sealed operations against the Git host.
    pub fn seal(&self, device: &Device, upload: Upload) -> Result<Vec<u8>> {
        match self.check() {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let scope = self.roster.roster.scope;
        let member = match self.roster.roster.member(self.account, device.id) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if upload.checkpoint.scope != scope
            || upload.checkpoint.signer != device.id
            || member.identity != device.identity()
        {
            return Err(Error::Scope);
        }
        let hash = match digest(&upload) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let pin = match self.roster.pin() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let manifest = Manifest {
            version: VERSION,
            minimum: VERSION,
            scope,
            pin,
            parent: self.parent.clone(),
            after: self.after,
            writer: device.id,
            digest: hash,
        };
        let proof = match device.attest("mirror", &manifest) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let body = match serde_json::to_vec(&Page {
            manifest,
            proof,
            upload,
        }) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let body = Zeroizing::new(body);
        if body.len() > OBJECT_LIMIT + 32768 {
            return Err(Error::Limit);
        }
        let chunks = body.chunks(OBJECT_LIMIT);
        let n = chunks.len();
        let mut blocks = Vec::with_capacity(n);
        for (i, chunk) in chunks.enumerate() {
            let domain =
                match serde_json::to_vec(&("sillok-private-git", VERSION, scope, pin, i, n)) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
            let block = match self.key.seal(&domain, chunk) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            blocks.push(block);
        }
        let bytes = match serde_json::to_vec(&Object { blocks }) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if bytes.len() > GIT_LIMIT {
            return Err(Error::Limit);
        }
        Ok(bytes)
    }

    /// Check archive, membership pin, parent, offset and writer before projecting any event.
    pub fn open(&self, bytes: &[u8]) -> Result<Opened> {
        match self.check() {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if bytes.len() > GIT_LIMIT {
            return Err(Error::Limit);
        }
        let object: Object = match serde_json::from_slice(bytes) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let n = object.blocks.len();
        if !(1..=2).contains(&n) {
            return Err(Error::Limit);
        }
        let scope = self.roster.roster.scope;
        let pin = match self.roster.pin() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut body = Zeroizing::new(Vec::new());
        for (i, block) in object.blocks.into_iter().enumerate() {
            let domain =
                match serde_json::to_vec(&("sillok-private-git", VERSION, scope, pin, i, n)) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
            let chunk = match self.key.open(&domain, &block) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if body.len() + chunk.len() > OBJECT_LIMIT + 32768 {
                return Err(Error::Limit);
            }
            body.extend_from_slice(&chunk);
        }
        let Page {
            manifest: m,
            proof,
            upload,
        } = match serde_json::from_slice::<Page>(&body) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        drop(body);
        if m.version != VERSION
            || m.minimum != VERSION
            || m.scope != scope
            || m.pin != pin
            || m.parent != self.parent
            || m.after != self.after
            || m.writer != upload.checkpoint.signer
            || upload.batch.generation != scope.stream
        {
            return Err(Error::Scope);
        }
        let member = match self.roster.roster.member(self.account, m.writer) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match member.identity.verify_proof("mirror", &m, &proof) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let hash = match digest(&upload) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if m.digest != hash {
            return Err(Error::Authentication);
        }
        let encoded = match serde_json::to_vec(&upload) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match upload.verify(
            &member.identity,
            scope,
            member.role,
            encoded.len(),
            encoded.len() > PAGE_LIMIT,
        ) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        drop(encoded);
        let mut events = Vec::with_capacity(upload.batch.changes.len());
        for object in &upload.batch.changes {
            let value = match object.open(
                &member.identity,
                self.account,
                scope,
                member.role,
                &self.key,
            ) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            events.push(value);
        }
        Ok(Opened { upload, events })
    }
}

/// Accept only full SHA-1 or SHA-256 object names. No Git revision expressions are valid identifiers.
pub fn valid_id(value: &str) -> bool {
    matches!(value.len(), 40 | 64)
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
