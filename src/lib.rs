//! Shared task history, encrypted vault and native client interfaces.
//!
//! The command line and published formats have independent compatibility contracts.
//! Rust modules are internal to this workspace and may change between releases.

// Bring in the native link directives for the SQLCipher OpenSSL provider.
#[cfg(all(not(target_arch = "wasm32"), not(target_vendor = "apple")))]
extern crate openssl_sys as _;

#[doc(hidden)]
#[cfg(not(target_arch = "wasm32"))]
pub mod app;
#[doc(hidden)]
#[cfg(not(target_arch = "wasm32"))]
pub mod cli;
#[doc(hidden)]
#[cfg(not(target_arch = "wasm32"))]
pub mod commands;
#[doc(hidden)]
#[cfg(not(target_arch = "wasm32"))]
pub mod context;
#[doc(hidden)]
pub mod domain;
#[doc(hidden)]
pub mod error;
#[doc(hidden)]
#[cfg(not(target_arch = "wasm32"))]
pub mod hook;
#[doc(hidden)]
#[cfg(not(target_arch = "wasm32"))]
pub mod legacy;
/// Bounded local requests shared by the CLI, helper and desktop.
pub mod local;
#[doc(hidden)]
#[cfg(not(target_arch = "wasm32"))]
pub mod logging;
#[doc(hidden)]
#[cfg(not(target_arch = "wasm32"))]
pub mod skill;
#[doc(hidden)]
pub mod storage;
#[doc(hidden)]
#[cfg(not(target_arch = "wasm32"))]
pub mod sync;
/// Encrypted profiles and their local transactional API.
pub mod vault;
