//! Authentication operations are authoritative. Session state, factors and one-use codes never use a cache.
use super::session::Principal;
use crate::{
    error::Result,
    identity::credential::{Change, Grant, Identity, Methods},
};
use sillok_wire::{
    account::Session,
    authorization::{Exchange, Renew, Start},
};
use uuid::Uuid;

/// Only protected or public verifier material may leave the repository.
pub struct Stored {
    pub user: Identity,
    pub verifier: Option<Vec<u8>>,
    pub seed: Option<Vec<u8>>,
}

/// Refresh-token reuse commits a revocation even though no session can be returned to the caller.
pub(crate) enum Refresh {
    Rotated(Session),
    Reused(Uuid),
}

/// Exchange and refresh are atomic state changes. Neither may be retried via a cached result.
pub(crate) trait Logins: Sync {
    fn begin(&self, request: &Start) -> impl Future<Output = Result<()>> + Send;
    fn challenge(&self, state: &str, consume: bool) -> impl Future<Output = Result<Start>> + Send;
    fn sign_in(
        &self,
        grant: Grant,
        exchange: &Exchange,
    ) -> impl Future<Output = Result<Session>> + Send;
    fn refresh(&self, request: Renew) -> impl Future<Output = Result<Refresh>> + Send;
    fn logout(&self, actor: Principal) -> impl Future<Output = Result<()>> + Send;
    fn prune(&self) -> impl Future<Output = Result<()>> + Send;
}

/// The verifier may be expensive to compute. Return owned, bounded data and use a versioned commit.
pub(crate) trait Factors: Sync {
    fn eligible(
        &self,
        invite: &[u8; 32],
        subject: &[u8; 32],
    ) -> impl Future<Output = Result<()>> + Send;
    fn lookup(&self, subject: [u8; 32]) -> impl Future<Output = Result<Option<Stored>>> + Send;
    fn key(
        &self,
        handle: Uuid,
        digest: &[u8; 32],
    ) -> impl Future<Output = Result<(Identity, Uuid, Vec<u8>)>> + Send;
    fn update_key(
        &self,
        id: Uuid,
        old: Vec<u8>,
        new: Vec<u8>,
    ) -> impl Future<Output = Result<()>> + Send;
    fn consume(
        &self,
        user: Identity,
        step: i64,
        upgrade: Option<Vec<u8>>,
    ) -> impl Future<Output = Result<()>> + Send;
    fn recover(
        &self,
        user: Identity,
        codes: &[[u8; 32]],
    ) -> impl Future<Output = Result<()>> + Send;
    fn methods(&self, user: Identity) -> impl Future<Output = Result<Methods>> + Send;
    fn existing_keys(&self, user: Identity) -> impl Future<Output = Result<Vec<Vec<u8>>>> + Send;
    /// Return the affected account so only its sessions close after commit.
    fn change(&self, user: Identity, change: Change) -> impl Future<Output = Result<Uuid>> + Send;
}
