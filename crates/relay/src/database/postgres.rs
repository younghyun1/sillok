//! PostgreSQL adapters. Only startup and database code receive unrestricted pool access.
use super::{
    accounts, ack, append,
    connect::{Pool, acquire},
    devices, membership, scope, streams,
};
use crate::{
    error::{Error, Result},
    repository::{
        changes::Changes,
        directory::{Directory, Memberships},
        session::{Principal, Sessions},
    },
};
use diesel_async::AsyncConnection;
use sillok_wire::{
    directory::{Accept, Address, Admission, Contact, Head, Inventory, ReceiptState},
    membership::{Rotation, Signed},
    protocol::Cursor,
    recovery::Restoration,
    transfer::{Accepted, Upload},
};
use uuid::Uuid;

/// Clones share a bounded connection pool. No connection is reserved between operations.
#[derive(Clone)]
pub(crate) struct Postgres(pub(super) Pool);

impl Postgres {
    /// Bound once at startup after the runtime role and account key have been verified.
    pub(crate) fn new(pool: Pool) -> Self {
        Self(pool)
    }
}

impl Sessions for Postgres {
    async fn resolve(&self, digest: [u8; 32]) -> Result<Principal> {
        let mut cx = match acquire(&self.0).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        scope::principal(&mut cx, digest).await
    }
    async fn ready(&self) -> Result<()> {
        let mut cx = match acquire(&self.0).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        scope::check_runtime(&mut cx).await
    }
}

impl Changes for Postgres {
    async fn append(
        &self,
        actor: Principal,
        stream: Uuid,
        batch: Upload,
        size: usize,
        large: bool,
    ) -> Result<(Accepted, bool)> {
        append::append(&self.0, actor, stream, batch, size, large).await
    }
    async fn acknowledge(
        &self,
        actor: Principal,
        stream: Uuid,
        cursor: Cursor,
    ) -> Result<(ReceiptState, bool)> {
        ack::acknowledge(&self.0, actor, stream, cursor).await
    }
}

impl Directory for Postgres {
    async fn invite(&self, actor: Principal, subject: Option<[u8; 32]>) -> Result<String> {
        let mut conn = match acquire(&self.0).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        conn.transaction(async |cx| {
            let current = match scope::principal(cx, actor.access).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            match current.recent() {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            if !current.admin
                || current.login != actor.login
                || current.device != actor.device
                || current.account != actor.account
            {
                return Err(Error::Forbidden);
            }
            accounts::issue(cx, false, subject).await
        })
        .await
    }
    async fn contact(&self, actor: Principal, address: Address) -> Result<Contact> {
        devices::contact(&self.0, actor, address).await
    }
    async fn inventory(&self, actor: Principal) -> Result<Inventory> {
        devices::inventory(&self.0, actor).await
    }
    async fn revoke(&self, actor: Principal, device: Uuid) -> Result<Vec<Uuid>> {
        devices::revoke(&self.0, actor, device).await
    }
}

impl Memberships for Postgres {
    async fn enroll(&self, actor: Principal, root: Signed) -> Result<()> {
        membership::enroll(&self.0, actor, root).await
    }
    async fn rotate(&self, actor: Principal, change: Rotation) -> Result<Uuid> {
        membership::rotate(&self.0, actor, change).await
    }
    async fn heads(&self, actor: Principal, stream: Option<Uuid>) -> Result<Vec<Head>> {
        streams::list(&self.0, actor, stream).await
    }
    async fn admission(&self, actor: Principal, stream: Uuid, epoch: i64) -> Result<Admission> {
        streams::admission(&self.0, actor, stream, epoch).await
    }
    async fn accept(&self, actor: Principal, invitation: Accept) -> Result<()> {
        streams::accept(&self.0, actor, invitation).await
    }
    async fn restoration(&self, actor: Principal, stream: Uuid) -> Result<Restoration> {
        streams::proof(&self.0, actor, stream).await
    }
}
