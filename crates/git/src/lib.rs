//! Noninteractive Git plumbing shared by private mirrors and independent server backups.
#![forbid(unsafe_code)]
pub mod error;
pub mod history;
pub mod process;
pub mod publication;
#[cfg(test)]
mod tests;
