//! Directory and session operations reuse the authenticated HTTP pool.

use crate::{
    Error, Result,
    client::{User, send},
};
use sillok_wire::{
    directory::{Accept, Address, Contact},
    membership::Rotation,
};
use uuid::Uuid;

impl User<'_> {
    /// Explicit device management is separate from routine synchronization.
    pub async fn inventory(&self) -> Result<sillok_wire::directory::Inventory> {
        let value =
            match send::<sillok_wire::directory::Inventory>(self.get("devices"), 2 * 1024 * 1024)
                .await
            {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
        if value.validate(self.session.device).is_err() {
            return Err(Error::Integrity);
        }
        Ok(value)
    }

    /// Directory output must still be pinned independently by the caller.
    pub async fn contact(&self, address: Address) -> Result<Contact> {
        let result: Contact = match send(self.post("devices/contact", &address), 24576).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if result.account != address.account || result.identity.device != address.device {
            return Err(Error::Integrity);
        }
        Ok(result)
    }

    /// The caller has already verified the owner fingerprint and history policy.
    pub async fn accept(&self, request: &Accept) -> Result<()> {
        send(self.post("invitations/accept", request), 256).await
    }

    /// The current membership must authorize the transition from the previous stream.
    pub async fn rotate(&self, change: &Rotation) -> Result<()> {
        let id = match change.membership.roster.parent {
            Some(scope) => scope.stream,
            None => return Err(Error::Integrity),
        };
        send(self.post(&format!("streams/{id}/rotate"), change), 256).await
    }

    /// Only the service administrator can issue an account enrollment.
    pub async fn invite_account(&self, subject: Option<&str>) -> Result<String> {
        send(
            self.post("accounts/invite", &serde_json::json!({"subject":subject})),
            2048,
        )
        .await
    }

    /// Remove an old device session. Archive owners must separately revoke the corresponding grants.
    pub async fn revoke(&self, id: Uuid) -> Result<()> {
        let request = self
            .relay
            .http
            .delete(self.relay.origin.api(&format!("devices/{id}")))
            .bearer_auth(&self.session.access);
        send(request, 256).await
    }

    /// Install or remove a private background refresh destination.
    pub async fn push(&self, registration: &Option<sillok_wire::push::Registration>) -> Result<()> {
        send(self.post("push", registration), 256).await
    }

    /// Sign out on the active installation.
    pub async fn logout(&self) -> Result<()> {
        send(self.post("auth/logout", &()), 256).await
    }
}
