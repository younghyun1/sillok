//! Bounded mobile view models and lifecycle. Rust owns all domain transitions.
uniffi::setup_scaffolding!();
pub mod account;
pub mod actions;
pub mod agenda;
pub mod backup;
pub mod browse;
pub mod code;
pub mod composer;
pub mod criteria;
pub mod definition;
pub mod drafts;
pub mod edits;
pub mod error;
pub mod gate;
pub mod inventory;
pub mod library;
pub mod manage;
pub mod notification;
pub mod parents;
pub mod report;
pub mod reviews;
pub mod search;
pub mod sharing;
pub mod snooze;
#[cfg(test)]
mod tests;
pub mod travel;
