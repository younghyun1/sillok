//! Repository operations preserve permission checks and aggregate transaction boundaries.
use super::session::Principal;
use crate::error::Result;
use sillok_wire::{
    directory::{Accept, Address, Admission, Contact, Head, Inventory},
    membership::{Rotation, Signed},
    recovery::Restoration,
};
use uuid::Uuid;

/// Identity directory queries return only the caller's authorized subset.
pub(crate) trait Directory: Sync {
    fn invite(
        &self,
        actor: Principal,
        subject: Option<[u8; 32]>,
    ) -> impl Future<Output = Result<String>> + Send;
    fn contact(
        &self,
        actor: Principal,
        address: Address,
    ) -> impl Future<Output = Result<Contact>> + Send;
    fn inventory(&self, actor: Principal) -> impl Future<Output = Result<Inventory>> + Send;
    fn revoke(
        &self,
        actor: Principal,
        device: Uuid,
    ) -> impl Future<Output = Result<Vec<Uuid>>> + Send;
}

/// Admission and rotation are complete signed state changes, never generic record updates.
pub(crate) trait Memberships: Sync {
    fn enroll(&self, actor: Principal, root: Signed) -> impl Future<Output = Result<()>> + Send;
    fn rotate(
        &self,
        actor: Principal,
        change: Rotation,
    ) -> impl Future<Output = Result<Uuid>> + Send;
    fn heads(
        &self,
        actor: Principal,
        stream: Option<Uuid>,
    ) -> impl Future<Output = Result<Vec<Head>>> + Send;
    fn admission(
        &self,
        actor: Principal,
        stream: Uuid,
        epoch: i64,
    ) -> impl Future<Output = Result<Admission>> + Send;
    fn accept(
        &self,
        actor: Principal,
        invitation: Accept,
    ) -> impl Future<Output = Result<()>> + Send;
    fn restoration(
        &self,
        actor: Principal,
        stream: Uuid,
    ) -> impl Future<Output = Result<Restoration>> + Send;
}
