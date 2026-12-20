//! Network lifecycle independent of GUI, platform callbacks and database ownership.
#![forbid(unsafe_code)]
mod access;
mod callback;
mod commands;
mod control;
pub mod embedded;
pub mod error;
pub mod git;
pub mod queue;
mod rounds;
mod runtime;
mod session;
pub mod store;
mod stream;
pub mod worker;
