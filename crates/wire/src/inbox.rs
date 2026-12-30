//! Device-local write-only inbox. Never decode these unsigned packets as grants.
use crate::{Error, OBJECT_LIMIT, Result, device::Device};
use age::pq;
use zeroize::Zeroizing;

const DOMAIN: &[u8] = b"sillok-inbox-v1\0";

/// Only a hybrid recipient can accept a locked submission.
pub fn seal(recipient: &str, body: &impl serde::Serialize) -> Result<Vec<u8>> {
    let key = match recipient.parse::<pq::Recipient>() {
        Ok(value) => value,
        Err(_) => return Err(Error::Invalid),
    };
    let mut data = Zeroizing::new(DOMAIN.to_vec());
    if let Err(error) = serde_json::to_writer(&mut *data, body) {
        return Err(error.into());
    }
    if data.len() > OBJECT_LIMIT {
        return Err(Error::Limit);
    }
    match age::encrypt(&key, &data) {
        Ok(packet) if packet.len() <= OBJECT_LIMIT => Ok(packet),
        Ok(_) => Err(Error::Limit),
        Err(error) => Err(error.into()),
    }
}

impl Device {
    /// This is untrusted input. The caller must enforce creation-only semantics.
    pub fn open_submission<T: serde::de::DeserializeOwned>(&self, packet: &[u8]) -> Result<T> {
        let data = match self.receive(packet) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match data.strip_prefix(DOMAIN) {
            Some(bytes) => match serde_json::from_slice(bytes) {
                Ok(value) => Ok(value),
                Err(error) => Err(error.into()),
            },
            None => Err(Error::Invalid),
        }
    }
}
