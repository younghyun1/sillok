//! Sillok: a structured chronicle of agent work.
//!
//! The library target exists for the `sillok` binary, integration tests, and
//! examples. Only the command-line interface and the v3 event format are
//! covered by semantic versioning; these modules may change in any release.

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
