//! Authenticate the root before accepting ordered encrypted records.
use crate::{
    blocks::{Index, context},
    error::{Error, Result},
    snapshot::{Manifest, PACKED, PACKED_LIMIT, Root, VERSION},
};
use sillok::vault::browser_limits::BLOCK_BYTES as BLOCK;
use sillok_wire::{
    box_key::{Ciphertext, Cost, Key},
    local::{Header, Kit},
};
use zeroize::Zeroizing;

/// Authenticate the root before allocating for any blocks, even when importing a backup.
pub(crate) struct Reader {
    pub index: Index,
    pub image: Zeroizing<Vec<u8>>,
    next: usize,
    // Only retained until the final block authenticates.
    pub prior: Option<Key>,
}

impl Reader {
    /// Both password and temporary unlock use the same size and header limits.
    pub(super) fn validate(root: &Root) -> Result<()> {
        let limit = match root.version {
            VERSION => 512 * 1024,
            PACKED => PACKED_LIMIT + 16,
            _ => return Err(Error::Storage),
        };
        if root.sealed.data.len() > limit
            || root.header.cost != Cost::PORTABLE
            || root.header.profile.is_nil()
            || root.revision.is_nil()
        {
            return Err(Error::Storage);
        }
        Ok(())
    }

    /// Resolve the durable credential before authenticating the current manifest.
    pub fn new(root: Root, password: &str, recovery: Option<(&str, &str)>) -> Result<Self> {
        if let Err(error) = Self::validate(&root) {
            return Err(error);
        }
        let header = &root.header;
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
        Self::authenticate(root, key, recovery.map(|(_, fresh)| (password, fresh)))
    }

    /// A remembered key never bypasses root, block or revision validation.
    pub(super) fn authenticate(
        root: Root,
        key: Key,
        replacement: Option<(&str, &str)>,
    ) -> Result<Self> {
        let mut header = root.header;
        let context = match serde_json::to_vec(&(
            "sillok-browser-manifest",
            root.version,
            root.revision,
            &header,
        )) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let bytes = match key.open(&context, &root.sealed) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let manifest = match Manifest::decode(root.version, &bytes) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        drop(bytes);
        let mut image = Zeroizing::new(Vec::new());
        if image.try_reserve_exact(manifest.len).is_err() {
            return Err(Error::Limit);
        }
        let mut prior = None;
        let mut active = key;
        if let Some((password, fresh)) = replacement {
            let kit = match Kit::parse(fresh) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if header.recover(&kit).is_ok() {
                return Err(Error::Invalid);
            }
            prior = Some(active);
            active = match Key::random() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let updated =
                match Header::create(header.profile, password, &kit, &active, Cost::PORTABLE) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
            header = updated;
        }
        let index = Index::opened(
            header,
            active,
            root.revision,
            manifest,
            replacement.is_some(),
        );
        Ok(Self {
            index,
            image,
            next: 0,
            prior,
        })
    }

    pub fn total(&self) -> usize {
        self.index.manifest().hashes.len()
    }

    pub fn append(&mut self, position: usize, packet: &Ciphertext) -> Result<()> {
        if position != self.next {
            return Err(Error::Storage);
        }
        let manifest = self.index.manifest();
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
        let key = match &self.prior {
            Some(previous) => previous,
            None => self.index.key(),
        };
        let data = match key.open(&context, packet) {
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
        self.next == self.total() && self.image.len() == self.index.manifest().len
    }
}
