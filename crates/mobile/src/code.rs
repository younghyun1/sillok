//! Black and white modules, drawn with a quiet zone in native coordinates. No camera data enters Rust.
use crate::error::{Fault, Result};
use qrcode::{Color, QrCode};
use sillok_wire::pairing::{Approval, Recipient};

/// Accept only a public pairing or grant code. Never render local kit material.
#[uniffi::export]
pub fn qr_modules(code: String) -> Result<Vec<u8>> {
    if Recipient::parse(&code).is_err() && Approval::parse(&code).is_err() {
        return Err(Fault::Denied);
    }
    let symbol = match QrCode::new(code.as_bytes()) {
        Ok(value) => value,
        Err(_) => return Err(Fault::Failed),
    };
    Ok(symbol
        .into_colors()
        .into_iter()
        .map(|value| u8::from(value == Color::Dark))
        .collect())
}
