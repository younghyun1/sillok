//! Only committed, consented, encrypted endpoints leave the push repository.
use super::session::Principal;
use crate::error::Result;
use sillok_wire::{box_key::Key, push::Registration};
use uuid::Uuid;

/// A registration can only be opened with the separate provider key.
pub(crate) trait Destination: Send {
    fn open(&self, key: &Key) -> Result<Registration>;
}

/// Claim enforces membership and coalescing before provider work leaves the process.
pub(crate) trait Endpoints: Send + Sync + 'static {
    type Target: Destination;
    fn register(
        &self,
        actor: Principal,
        key: Option<&Key>,
        value: Option<Registration>,
    ) -> impl Future<Output = Result<()>> + Send;
    fn claim(
        &self,
        actor: Principal,
        stream: Uuid,
    ) -> impl Future<Output = Result<Vec<Self::Target>>> + Send;
}
