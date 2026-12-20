//! Versioned browser snapshot format. Neither content nor plaintext digests cross the worker boundary.
use serde::{Deserialize, Serialize};
use sillok_wire::{box_key::Ciphertext, local::Header};
use uuid::Uuid;

pub(crate) const VERSION: u8 = 1;
pub(crate) const BLOCK: usize = 16 * 1024;
pub(crate) const MAX: usize = 32 * 1024 * 1024;

/// Block digests and SQLite length are themselves encrypted. No task identifier or plaintext hash is public.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    pub len: usize,
    pub hashes: Vec<[u8; 32]>,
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
    pub version: u8,
    pub revision: Uuid,
    pub header: &'a Header,
    pub sealed: Ciphertext,
}
