//! Authenticate a vault incrementally in the dedicated browser worker.
use super::{Browser, Export, decode, doctor, open};
use crate::{error::Error, lease, reader::Reader, snapshot::ROOT_LIMIT};
use wasm_bindgen::prelude::*;

/// Hold a partially decrypted vault until every expected block is present.
#[wasm_bindgen]
pub struct Unlock(Reader, Option<lease::Identity>);

#[wasm_bindgen]
impl Unlock {
    /// Supply both recovery codes to rotate the password and recovery kit together.
    #[wasm_bindgen(constructor)]
    pub fn new(root: &str, password: &str, previous: &str, fresh: &str) -> Export<Self> {
        if root.len() > ROOT_LIMIT || previous.is_empty() != fresh.is_empty() {
            return Err(Error::Invalid.into());
        }
        let replace = (!previous.is_empty()).then_some((previous, fresh));
        let root = match decode(root) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let reader = match Reader::new(root, password, replace) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(Self(reader, None))
    }

    /// Reopen through the worker's authenticated, time-limited browser grant.
    pub fn reopen(root: &str, material: &mut [u8], packet: &str) -> Export<Self> {
        let wrapping = match lease::take(material) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if root.len() > ROOT_LIMIT {
            return Err(Error::Invalid.into());
        }
        let root = match decode(root) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match lease::open(root, wrapping, packet) {
            Ok((reader, identity)) => Ok(Self(reader, Some(identity))),
            Err(error) => Err(error.into()),
        }
    }

    /// The count comes from the authenticated manifest.
    pub fn total(&self) -> usize {
        self.0.total()
    }

    /// Read one encrypted block, in order, without a second whole-image buffer.
    pub fn load(&mut self, position: usize, raw: &str) -> Export<()> {
        if raw.len() > 24 * 1024 {
            return Err(Error::Limit.into());
        }
        let packet = match decode(raw) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match self.0.append(position, &packet) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    /// The new password header is committed before the first request after recovery.
    pub fn finish(mut self, importing: bool) -> Export<Browser> {
        if !self.0.complete() {
            return Err(Error::Storage.into());
        }
        let mut vault = match open(&self.0.index, Some(self.0.image.as_slice())) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        drop(self.0.image);
        if let Some(bound) = self.1
            && (bound.account != vault.account() || bound.device != vault.device())
        {
            return Err(Error::Locked.into());
        }
        if importing {
            self.0.index.imported();
        }
        match doctor(&vault) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        if importing || self.0.prior.is_some() {
            match vault.forget_session() {
                Ok(()) => {}
                Err(error) => return Err(Error::Vault(error).into()),
            }
        }
        Ok(Browser::ready(self.0.index, vault))
    }
}
