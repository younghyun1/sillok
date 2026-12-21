//! Standalone WASM helpers that do not open a vault.
use crate::error::Error;
use sillok_wire::{
    local::Kit,
    pairing::{Approval, Recipient},
};
use wasm_bindgen::prelude::*;
type Export<T> = std::result::Result<T, JsError>;

/// Generate an independent recovery credential before the user confirms enrollment.
#[wasm_bindgen]
pub fn recovery_kit() -> Export<String> {
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(kit.reveal().to_string())
}

/// Generate a bit matrix only for syntactically valid public pairing material.
#[wasm_bindgen]
pub fn pairing(code: &str) -> Export<Vec<u8>> {
    if code.len() > 256 || (Recipient::parse(code).is_err() && Approval::parse(code).is_err()) {
        return Err(Error::Invalid.into());
    }
    let matrix = match qrcode::QrCode::new(code) {
        Ok(value) => value,
        Err(_) => return Err(Error::Invalid.into()),
    };
    Ok(matrix
        .into_colors()
        .into_iter()
        .map(|v| u8::from(v == qrcode::Color::Dark))
        .collect())
}
