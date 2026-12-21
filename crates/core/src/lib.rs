//! Deterministic types shared by native clients, the service and the browser.
#![forbid(unsafe_code)]

pub mod action;
pub mod analytics;
pub mod chores;
pub mod empty;
pub mod error;
pub mod outline;
pub mod policy;
pub mod schedule;
pub mod task;
pub mod view;

pub use error::{Error, Result};

/// Version of the bundled zone rules used by all schedule calculations.
pub const TZDB: &str = jiff_tzdb::VERSION;
pub mod client;
pub mod paging;
