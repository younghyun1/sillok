//! A commit authenticates the exact ordered block list. Only changed ciphertext goes to IndexedDB.
use crate::error::{Error, Result};
use serde::{Deserialize, Serialize};
use sillok_wire::{
    box_key::{Ciphertext, Cost, Key},
    local::{Header, Kit},
};
use uuid::Uuid;
use zeroize::Zeroizing;

const VERSION: u8 = 1;
const BLOCK: usize = 16 * 1024;
const MAX: usize = 32 * 1024 * 1024;

/// Block digests and SQLite length are themselves encrypted. No task identifier or plaintext hash is public.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    len: usize,
    hashes: Vec<[u8; 32]>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Root {
    pub version: u8,
    pub revision: Uuid,
    pub header: Header,
    pub sealed: Ciphertext,
}

/// Repeated saves for the same root have no effect. Stale writers cannot publish a valid delta.
#[derive(Serialize)]
pub(crate) struct Delta<'a> {
    pub base: Option<Uuid>,
    pub root: Descriptor<'a>,
    pub total: usize,
    pub blocks: Vec<(usize, Ciphertext)>,
}

#[derive(Serialize)]
pub(crate) struct Descriptor<'a> {
    version: u8,
    revision: Uuid,
    header: &'a Header,
    sealed: Ciphertext,
}

/// No decrypted image is shared with JavaScript. Dropping the worker releases all keys and heap pages.
pub(crate) struct Index {
    header: Header,
    key: Key,
    saved: Option<Uuid>,
    manifest: Manifest,
    pending: Option<(Uuid, Manifest)>,
    rewrap: bool,
}

/// Authenticate the root before allocating for any blocks, even when importing a backup.
pub(crate) struct Reader {
    pub index: Index,
    pub image: Zeroizing<Vec<u8>>,
    next: usize,
}

impl Reader {
    pub fn new(root: Root, password: &str, recovery: Option<(&str, &str)>) -> Result<Self> {
        if root.version != VERSION
            || root.header.cost != Cost::PORTABLE
            || root.header.profile.is_nil()
            || root.revision.is_nil()
            || root.sealed.data.len() > 512 * 1024
        {
            return Err(Error::Storage);
        }
        let mut header = root.header;
        let key = match recovery {
            Some((previous, _)) => {
                let kit = match Kit::parse(previous) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                match header.recover(&kit) {
                    Ok(key) => key,
                    Err(_) => return Err(Error::Locked),
                }
            }
            None => match header.unlock(password) {
                Ok(key) => key,
                Err(_) => return Err(Error::Locked),
            },
        };
        let context =
            match serde_json::to_vec(&("sillok-browser-manifest", VERSION, root.revision, &header))
            {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
        let bytes = match key.open(&context, &root.sealed) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let manifest: Manifest = match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        drop(bytes);
        if manifest.len > MAX
            || manifest.len == 0
            || !manifest.len.is_multiple_of(4096)
            || manifest.hashes.len() != manifest.len.div_ceil(BLOCK)
        {
            return Err(Error::Limit);
        }
        let image = Zeroizing::new(Vec::with_capacity(manifest.len));
        if let Some((_, fresh)) = recovery {
            let kit = match Kit::parse(fresh) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let updated = match Header::create(header.profile, password, &kit, &key, Cost::PORTABLE)
            {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            header = updated;
        }
        let index = Index {
            header,
            key,
            saved: Some(root.revision),
            manifest,
            pending: None,
            rewrap: recovery.is_some(),
        };
        Ok(Self {
            index,
            image,
            next: 0,
        })
    }

    pub fn total(&self) -> usize {
        self.index.manifest.hashes.len()
    }

    pub fn append(&mut self, position: usize, packet: &Ciphertext) -> Result<()> {
        if position != self.next {
            return Err(Error::Storage);
        }
        let manifest = &self.index.manifest;
        let Some(digest) = manifest.hashes.get(position) else {
            return Err(Error::Storage);
        };
        let expected = BLOCK.min(manifest.len.saturating_sub(self.image.len()));
        if packet.data.len() != expected + 16 {
            return Err(Error::Storage);
        }
        let context = match context(self.index.profile(), position, digest) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let data = match self.index.key.open(&context, packet) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if blake3::hash(&data).as_bytes() != digest {
            return Err(Error::Storage);
        }
        self.image.extend_from_slice(&data);
        self.next += 1;
        Ok(())
    }

    pub fn complete(&self) -> bool {
        self.next == self.total() && self.image.len() == self.index.manifest.len
    }
}

fn context(profile: Uuid, slot: usize, hash: &[u8; 32]) -> Result<Vec<u8>> {
    let bytes = match serde_json::to_vec(&("sillok-browser-block", VERSION, profile, slot, hash)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(bytes)
}

impl Index {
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
            rewrap: false,
        })
    }

    pub fn profile(&self) -> Uuid {
        self.header.profile
    }

    pub fn ready(&self) -> bool {
        self.pending.is_none()
    }

    /// Complete only after the strict-durability transaction succeeds. A failed write forces a lock.
    pub fn published(&mut self, revision: Uuid) -> Result<()> {
        if self.pending.as_ref().is_none_or(|(id, _)| *id != revision) {
            return Err(Error::Pending);
        }
        let Some((id, manifest)) = self.pending.take() else {
            return Err(Error::Pending);
        };
        self.manifest = manifest;
        self.saved = Some(id);
        self.rewrap = false;
        Ok(())
    }

    /// Borrow SQLite's serialized view. Retain only 32 bytes of bookkeeping per block.
    pub fn stage<'a>(&'a mut self, bytes: &[u8]) -> Result<Option<Delta<'a>>> {
        if !self.ready() {
            return Err(Error::Pending);
        }
        if bytes.len() > MAX || bytes.is_empty() || !bytes.len().is_multiple_of(4096) {
            return Err(Error::Limit);
        }
        let total = bytes.len().div_ceil(BLOCK);
        let mut hashes = Vec::with_capacity(total);
        let mut blocks = Vec::new();
        for (position, part) in bytes.chunks(BLOCK).enumerate() {
            let hash = *blake3::hash(part).as_bytes();
            if self.manifest.hashes.get(position) != Some(&hash) {
                let context = match context(self.profile(), position, &hash) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                let packet = match self.key.seal(&context, part) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                blocks.push((position, packet));
            }
            hashes.push(hash);
        }
        if !self.rewrap && blocks.is_empty() && bytes.len() == self.manifest.len {
            return Ok(None);
        }
        let manifest = Manifest {
            len: bytes.len(),
            hashes,
        };
        let revision = Uuid::new_v4();
        let context =
            match serde_json::to_vec(&("sillok-browser-manifest", VERSION, revision, &self.header))
            {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
        let bytes = match serde_json::to_vec(&manifest) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let sealed = match self.key.seal(&context, &bytes) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let root = Descriptor {
            version: VERSION,
            revision,
            header: &self.header,
            sealed,
        };
        self.pending = Some((revision, manifest));
        Ok(Some(Delta {
            base: self.saved,
            root,
            total,
            blocks,
        }))
    }
}
