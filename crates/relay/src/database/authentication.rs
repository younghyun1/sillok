//! Authentication repository. Every call acquires its own bounded database lease.
use super::{accounts, challenge, factors, postgres::Postgres, security, sessions};
use crate::{
    error::Result,
    identity::credential::{Change, Grant, Identity, Methods},
    repository::{
        auth::{Factors, Logins, Refresh, Stored},
        session::Principal,
    },
};
use sillok_wire::{
    account::Session,
    authorization::{Exchange, Renew, Start},
};
use uuid::Uuid;

impl Logins for Postgres {
    async fn begin(&self, request: &Start) -> Result<()> {
        challenge::begin(&self.0, request).await
    }
    async fn challenge(&self, state: &str, consume: bool) -> Result<Start> {
        challenge::lookup(&self.0, state, consume).await
    }
    async fn sign_in(&self, grant: Grant, exchange: &Exchange) -> Result<Session> {
        accounts::sign_in(&self.0, grant, exchange).await
    }
    async fn refresh(&self, request: Renew) -> Result<Refresh> {
        sessions::refresh(&self.0, request).await
    }
    async fn logout(&self, actor: Principal) -> Result<()> {
        sessions::logout(&self.0, actor).await
    }
    async fn prune(&self) -> Result<()> {
        challenge::prune(&self.0).await
    }
}

impl Factors for Postgres {
    async fn eligible(&self, invite: &[u8; 32], subject: &[u8; 32]) -> Result<()> {
        factors::eligible(&self.0, invite, subject).await
    }
    async fn lookup(&self, subject: [u8; 32]) -> Result<Option<Stored>> {
        factors::lookup(&self.0, subject).await
    }
    async fn key(&self, handle: Uuid, digest: &[u8; 32]) -> Result<(Identity, Uuid, Vec<u8>)> {
        factors::key(&self.0, handle, digest).await
    }
    async fn update_key(&self, id: Uuid, old: Vec<u8>, new: Vec<u8>) -> Result<()> {
        factors::update_key(&self.0, id, old, new).await
    }
    async fn consume(&self, user: Identity, step: i64, upgrade: Option<Vec<u8>>) -> Result<()> {
        factors::consume(&self.0, user, step, upgrade).await
    }
    async fn recover(&self, user: Identity, codes: &[[u8; 32]]) -> Result<()> {
        factors::recover(&self.0, user, codes).await
    }
    async fn methods(&self, user: Identity) -> Result<Methods> {
        factors::methods(&self.0, user).await
    }
    async fn existing_keys(&self, user: Identity) -> Result<Vec<Vec<u8>>> {
        factors::existing_keys(&self.0, user).await
    }
    async fn change(&self, user: Identity, change: Change) -> Result<Uuid> {
        security::change(&self.0, user, change).await
    }
}
