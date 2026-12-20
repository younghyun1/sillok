//! Protect Valkey independently of end-to-end encryption, including stream identifiers and cursors.
use crate::{
    error::{Error, Result},
    identity::secrets::Keys,
    repository::changes::PageKey,
};
use bytes::Bytes;
use sillok_link::origin::Origin;
use sillok_wire::{
    PAGE_LIMIT,
    box_key::{Ciphertext, Key},
};
use uuid::Uuid;
use zeroize::Zeroizing;

/// Address tag, nonce and Poly1305 tag. Larger objects bypass both cache levels.
pub(super) const LIMIT: usize = 32 + 24 + 16 + PAGE_LIMIT;

/// Independent derivation contexts keep a cache credential separate from authentication state.
pub(super) struct Protection {
    lookup: Zeroizing<[u8; 32]>,
    encryption: Key,
    prefix: String,
}

pub(super) struct Address {
    pub(super) name: String,
    tag: [u8; 32],
}

impl Protection {
    /// Only official ciphertext pages cross this boundary. Never pass bearer or recovery data.
    pub(super) fn new(keys: &Keys, origin: &Origin) -> Result<Self> {
        let context = origin.as_str().as_bytes();
        let lookup = Zeroizing::new(keys.digest("page index v1", Uuid::nil(), context));
        let secret = Zeroizing::new(keys.digest("page encryption v1", Uuid::nil(), context));
        let encryption = match Key::read(secret.as_ref()) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        drop(secret);
        let prefix =
            blake3::keyed_hash(&lookup, b"sillok cache namespace").to_hex()[..24].to_owned();
        Ok(Self {
            lookup,
            encryption,
            prefix,
        })
    }

    /// The full tag authenticates the visibility policy. Direct mapping to 512 slots also
    /// bounds each deployment on a shared server even before TTL or server eviction.
    pub(super) fn address(&self, key: PageKey) -> Address {
        let mut hash = blake3::Hasher::new_keyed(&self.lookup);
        hash.update(b"sillok sealed delivery v1")
            .update(&sillok_wire::VERSION.to_be_bytes())
            .update(key.archive.as_bytes())
            .update(key.stream.as_bytes())
            .update(key.generation.as_bytes());
        for value in [key.epoch, key.since, key.floor, key.after, key.head] {
            hash.update(&value.to_be_bytes());
        }
        // A rolling upgrade can share Valkey with a JSON-only writer. Its
        // existing addresses remain valid exclusively for JSON requests.
        if key.codec != sillok_wire::codec::Codec::Json {
            hash.update(key.codec.media_type().as_bytes());
        }
        let tag = *hash.finalize().as_bytes();
        let slot = u16::from_be_bytes([tag[0], tag[1]]) % 512;
        Address {
            name: format!("sillok:pages:v1:{}:{slot}", self.prefix),
            tag,
        }
    }

    /// The tag and nonce follow the ciphertext so no second encoded representation is needed.
    pub(super) fn seal(&self, address: &Address, body: &Bytes) -> Result<Vec<u8>> {
        if body.is_empty() || body.len() > PAGE_LIMIT {
            return Err(Error::Limit);
        }
        let mut packet = match self.encryption.seal(&address.tag, body) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        packet.data.reserve(56);
        packet.data.extend_from_slice(&packet.nonce);
        packet.data.extend_from_slice(&address.tag);
        Ok(packet.data)
    }

    /// An unrelated value in a reused slot is an ordinary miss. Authentication errors also force
    /// a fresh authorized read. No received bytes are returned until the AEAD has verified.
    pub(super) fn open(&self, address: &Address, mut raw: Vec<u8>) -> Result<Option<Bytes>> {
        if raw.is_empty() {
            return Ok(None);
        }
        if raw.len() <= 72 || raw.len() > LIMIT {
            return Err(Error::Invalid);
        }
        let end = raw.len() - 56;
        if raw[end + 24..] != address.tag {
            return Ok(None);
        }
        let mut nonce = [0; 24];
        nonce.copy_from_slice(&raw[end..end + 24]);
        raw.truncate(end);
        let mut body = match self
            .encryption
            .open(&address.tag, &Ciphertext { nonce, data: raw })
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(Some(Bytes::from(std::mem::take(&mut *body))))
    }
}
