//! Length-prefixed recovery reader. Only one bounded batch and one lookahead proof live in memory.

use super::append::Sealed;
use crate::error::{Error, Result};
use sillok_wire::{
    OBJECT_LIMIT, PAGE_COUNT, PAGE_LIMIT, checkpoint::Checkpoint, envelope::Envelope,
    membership::Signed, recovery::Restoration,
};
use std::{
    fs::File,
    io::{BufReader, Read},
    path::PathBuf,
};
use uuid::Uuid;

/// A partially consumed encrypted repair. No file path or length is trusted.
pub(super) struct Source {
    input: BufReader<File>,
    proof: Option<Vec<u8>>,
    left: i64,
}

/// One original signature and its consecutive objects.
pub(super) struct Group {
    pub signer: Uuid,
    pub proof: Vec<u8>,
    pub entries: Vec<Sealed>,
}

impl Source {
    /// Authenticate the header separately before allowing any operations to be read.
    pub fn open(path: PathBuf) -> Result<(Restoration, Self)> {
        let file = match File::open(path) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let metadata = match file.metadata() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if !metadata.is_file() {
            return Err(Error::Invalid);
        }
        let mut source = Self {
            input: BufReader::new(file),
            proof: None,
            left: 0,
        };
        let bytes = match source.frame(65536) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let header = match serde_json::from_slice::<Restoration>(&bytes) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        source.left = match header
            .record
            .end
            .position
            .checked_sub(header.record.challenge.restored)
        {
            Some(n) if n >= 0 => n,
            _ => return Err(Error::Invalid),
        };
        Ok((header, source))
    }

    /// Reject an overlong or zero-length frame before attempting allocation.
    fn frame(&mut self, limit: usize) -> Result<Vec<u8>> {
        let mut length = [0; 4];
        match self.input.read_exact(&mut length) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let length = u32::from_be_bytes(length) as usize;
        if length == 0 || length > limit {
            return Err(Error::Limit);
        }
        let mut data = vec![0; length];
        match self.input.read_exact(&mut data) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(data)
    }

    /// Verify the post-quantum batch once, then verify the role and author of each sealed object.
    pub fn next(&mut self, doc: &Signed) -> Result<Option<Group>> {
        if self.left == 0 {
            let trailing = match self.input.read(&mut [0; 1]) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if trailing != 0 {
                return Err(Error::Conflict);
            }
            return Ok(None);
        }
        let proof = match self.proof.take() {
            Some(v) => v,
            None => match self.frame(65536) {
                Ok(v) => v,
                Err(error) => return Err(error),
            },
        };
        let checkpoint = match serde_json::from_slice::<Checkpoint>(&proof) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let scope = doc.roster.scope;
        let signer = checkpoint.signer;
        let Some(member) = doc
            .roster
            .members
            .iter()
            .find(|m| m.identity.device == signer)
        else {
            return Err(Error::Forbidden);
        };
        match checkpoint.verify(&member.identity, scope) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let mut size = proof.len();
        let mut entries = Vec::with_capacity(checkpoint.digests.len());
        loop {
            let data = match self.frame(OBJECT_LIMIT) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            size += data.len();
            if entries.len() >= PAGE_COUNT
                || entries.len() >= checkpoint.digests.len()
                || size
                    > if entries.is_empty() {
                        OBJECT_LIMIT - 512
                    } else {
                        PAGE_LIMIT
                    }
            {
                return Err(Error::Limit);
            }
            let object = match serde_json::from_slice::<Envelope>(&data) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            match object.verify(&member.identity, scope, member.role) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            match checkpoint.covers(&object) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            // All positions commit to the same encoding that a client reconstructs on download.
            let canonical = match serde_json::to_vec(&object) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if data != canonical {
                return Err(Error::Invalid);
            }
            entries.push(Sealed {
                id: object.header.operation,
                class: object.header.class,
                hash: *blake3::hash(&data).as_bytes(),
                data,
            });
            self.left -= 1;
            if self.left == 0 {
                break;
            }
            let next = match self.frame(65536) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if next != proof {
                self.proof = Some(next);
                break;
            }
        }
        Ok(Some(Group {
            signer,
            proof,
            entries,
        }))
    }
}
