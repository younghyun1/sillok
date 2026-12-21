//! Encrypted incremental browser storage and single-owner worker operations.
#![forbid(unsafe_code)]
#[cfg(target_arch = "wasm32")]
mod admission;
#[cfg(target_arch = "wasm32")]
mod auth;
#[cfg(target_arch = "wasm32")]
mod bindings;
#[cfg(any(target_arch = "wasm32", test))]
mod blocks;
#[cfg(target_arch = "wasm32")]
mod changes;
#[cfg(any(target_arch = "wasm32", test))]
mod error;
#[cfg(target_arch = "wasm32")]
mod flow;
#[cfg(any(target_arch = "wasm32", test))]
mod lease;
#[cfg(target_arch = "wasm32")]
mod local;
#[cfg(any(target_arch = "wasm32", test))]
mod reader;
#[cfg(target_arch = "wasm32")]
mod round;
#[cfg(target_arch = "wasm32")]
mod service;
#[cfg(any(target_arch = "wasm32", test))]
mod snapshot;
#[cfg(test)]
mod tests;
#[cfg(target_arch = "wasm32")]
mod utilities;
