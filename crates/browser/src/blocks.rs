//! A commit authenticates the exact ordered block list. Only changed ciphertext goes to IndexedDB.
use crate::error::{Error, Result};
use crate::snapshot::{Delta, Descriptor, Manifest, VERSION};
use sillok::vault::browser_limits::{BLOCK_BYTES as BLOCK, MAX_IMAGE, PAGE_BYTES};
use sillok_wire::{
    box_key::{Ciphertext, Cost, Key},
    local::{Header, Kit},
};
use uuid::Uuid;
use zeroize::Zeroizing;

/// No decrypted image is shared with JavaScript. Dropping the worker releases all keys and heap pages.
pub(crate) struct Index {
    header: Header,
    key: Key,
    saved: Option<Uuid>,
    manifest: Manifest,
    pending: Option<Pending>,
    rotating: bool,
}

/// Only one revision may be in flight. The worker must consume each scheduled slot exactly once.
struct Pending {
    revision: Uuid,
    manifest: Manifest,
    positions: Vec<usize>,
    emitted: usize,
}

pub(super) fn context(profile: Uuid, slot: usize, hash: &[u8; 32]) -> Result<Vec<u8>> {
    let bytes = match serde_json::to_vec(&("sillok-browser-block", VERSION, profile, slot, hash)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(bytes)
}

impl Index {
    /// The reader has authenticated the entire descriptor. No block is eligible to publish yet.
    pub(super) fn opened(
        header: Header,
        key: Key,
        revision: Uuid,
        manifest: Manifest,
        rotating: bool,
    ) -> Self {
        Self {
            header,
            key,
            saved: Some(revision),
            manifest,
            pending: None,
            rotating,
        }
    }

    pub(super) fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub(super) fn key(&self) -> &Key {
        &self.key
    }

    pub fn create(password: &str, kit: &Kit) -> Result<Self> {
        let key = match Key::random() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let header = match Header::create(Uuid::now_v7(), password, kit, &key, Cost::PORTABLE) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
            header,
            key,
            saved: None,
            manifest: Manifest {
                len: 0,
                hashes: Vec::new(),
            },
            pending: None,
            rotating: false,
        })
    }

    pub fn profile(&self) -> Uuid {
        self.header.profile
    }

    pub fn ready(&self) -> bool {
        self.pending.is_none()
    }

    /// Imports have no base revision on this device. Re-seal from the verified in-memory image.
    pub fn imported(&mut self) {
        self.saved = None;
        self.rotating = true;
    }

    /// Complete only after the strict-durability transaction succeeds. A failed write forces a lock.
    pub fn published(&mut self, revision: Uuid) -> Result<()> {
        if self
            .pending
            .as_ref()
            .is_none_or(|p| p.revision != revision || p.emitted != p.positions.len())
        {
            return Err(Error::Pending);
        }
        let Some(commit) = self.pending.take() else {
            return Err(Error::Pending);
        };
        self.manifest = commit.manifest;
        self.saved = Some(revision);
        self.rotating = false;
        Ok(())
    }

    /// Borrow SQLite's serialized view. Retain only 32 bytes of bookkeeping per block.
    pub fn stage<'a>(&'a mut self, bytes: &[u8]) -> Result<Option<Delta<'a>>> {
        if !self.ready() {
            return Err(Error::Pending);
        }
        if bytes.len() > MAX_IMAGE || bytes.is_empty() || !bytes.len().is_multiple_of(PAGE_BYTES) {
            return Err(Error::Limit);
        }
        let total = bytes.len().div_ceil(BLOCK);
        let mut hashes = Vec::with_capacity(total);
        let mut blocks = Vec::new();
        for (position, part) in bytes.chunks(BLOCK).enumerate() {
            let hash = *blake3::hash(part).as_bytes();
            if self.rotating || self.manifest.hashes.get(position) != Some(&hash) {
                blocks.push(position);
            }
            hashes.push(hash);
        }
        if !self.rotating && blocks.is_empty() && bytes.len() == self.manifest.len {
            return Ok(None);
        }
        let manifest = Manifest {
            len: bytes.len(),
            hashes,
        };
        let revision = Uuid::new_v4();
        let (version, bytes) = match manifest.encode() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let context =
            match serde_json::to_vec(&("sillok-browser-manifest", version, revision, &self.header))
            {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
        let sealed = match self.key.seal(&context, &Zeroizing::new(bytes)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let root = Descriptor {
            version,
            revision,
            header: &self.header,
            sealed,
        };
        let pending = self.pending.insert(Pending {
            revision,
            manifest,
            positions: blocks,
            emitted: 0,
        });
        Ok(Some(Delta {
            base: self.saved,
            root,
            total,
            blocks: &pending.positions,
        }))
    }

    /// Seal only the next requested block. The writer rejects edits while this revision is pending.
    pub fn packet(&mut self, bytes: &[u8], position: usize) -> Result<Ciphertext> {
        let Some(commit) = self.pending.as_mut() else {
            return Err(Error::Pending);
        };
        if commit.positions.get(commit.emitted) != Some(&position)
            || bytes.len() != commit.manifest.len
        {
            return Err(Error::Pending);
        }
        let Some(hash) = commit.manifest.hashes.get(position) else {
            return Err(Error::Storage);
        };
        let part = &bytes[position * BLOCK..bytes.len().min((position + 1) * BLOCK)];
        if blake3::hash(part).as_bytes() != hash {
            return Err(Error::Storage);
        }
        let context = match context(self.header.profile, position, hash) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let packet = match self.key.seal(&context, part) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        commit.emitted += 1;
        Ok(packet)
    }
}
