//! Wire representations of the two high-volume HTTPS messages. Signatures,
//! event plaintext and persistent objects always use the original canonical JSON.
use crate::{
    Error, OBJECT_LIMIT, PAGE_LIMIT, Result,
    transfer::{Delivery, Upload},
};
use serde::{Serialize, de::DeserializeOwned};

/// An authenticated directory response advertises the version accepted by this relay.
pub const CAPABILITY: &str = "sillok-transfer";
pub const BINARY: &str = "application/vnd.sillok.transfer.v1";

/// The binary schema is positional. Changing field order, enum tags or types
/// requires a new media type, independent of the signed-object version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Codec {
    Json,
    BinaryV1,
}

impl Codec {
    /// Only this exact media type opts a peer into the alternate encoding.
    pub const fn media_type(self) -> &'static str {
        match self {
            Self::Json => "application/json",
            Self::BinaryV1 => BINARY,
        }
    }

    /// Check byte and count limits before routing a locally generated upload.
    pub fn upload(self, batch: &Upload) -> Result<Vec<u8>> {
        let raw = match self.encode(batch) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match batch.batch.validate(raw.len(), raw.len() > PAGE_LIMIT) {
            Ok(()) => Ok(raw),
            Err(error) => Err(error),
        }
    }

    /// Decode exactly one upload before applying the authenticated route checks.
    pub fn read_upload(self, bytes: &[u8]) -> Result<Upload> {
        if bytes.len() > OBJECT_LIMIT {
            return Err(Error::Limit);
        }
        match self {
            Self::Json => match serde_json::from_slice(bytes) {
                Ok(value) => Ok(value),
                Err(error) => Err(error.into()),
            },
            Self::BinaryV1 => binary(bytes),
        }
    }

    /// Bound the final representation as well as the source rows.
    pub fn delivery(self, page: &Delivery) -> Result<Vec<u8>> {
        let bytes = match self.encode(page) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if page.entries.len() > 1 && bytes.len() > PAGE_LIMIT {
            return Err(Error::Limit);
        }
        Ok(bytes)
    }

    fn encode(self, value: &impl Serialize) -> Result<Vec<u8>> {
        let bytes = match self {
            Self::Json => match serde_json::to_vec(value) {
                Ok(bytes) => bytes,
                Err(error) => return Err(error.into()),
            },
            Self::BinaryV1 => match postcard::to_allocvec(value) {
                Ok(bytes) => bytes,
                Err(_) => return Err(Error::Invalid),
            },
        };
        if bytes.len() > OBJECT_LIMIT {
            return Err(Error::Limit);
        }
        Ok(bytes)
    }
}

/// Reject concatenated messages and input exceeding the outermost resource limit.
pub(crate) fn binary<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    if bytes.len() > OBJECT_LIMIT {
        return Err(Error::Limit);
    }
    match postcard::take_from_bytes(bytes) {
        Ok((value, [])) => Ok(value),
        _ => Err(Error::Invalid),
    }
}
