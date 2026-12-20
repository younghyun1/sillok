//! Configuration writers for the build tool and standalone service setup.
#![forbid(unsafe_code)]
mod credentials;
pub mod deploy;
pub mod manual;
#[cfg(all(unix, test))]
mod manual_tests;
#[cfg(all(unix, test))]
mod provisioning_tests;
