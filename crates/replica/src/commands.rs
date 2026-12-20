//! Explicit authenticated operations. Background reconciliation uses the same session and publisher.

use crate::{
    error::{Error, Result},
    session::Active,
};
use sillok::{
    local::network::{Control, Response},
    vault::replica::sharing::Policy,
};

impl Active {
    /// Resolve a recipient through the provider and recheck the pin in the trusted vault.
    pub(crate) async fn execute(&self, command: Control) -> Result<Response> {
        match command {
            Control::Publish { archive } => self.publish(archive).await,
            Control::Contact { address } => {
                let contact = match self.user().contact(address).await {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                let fingerprint = match contact.identity.fingerprint() {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                Ok(Response::Contact {
                    address,
                    fingerprint,
                })
            }
            Control::InviteAccount { subject } => {
                let token = match self.user().invite_account(subject.as_deref()).await {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                Ok(Response::Enrollment { token })
            }
            Control::Invite {
                archive,
                address,
                fingerprint,
                role,
                history,
            } => {
                let contact = match self.user().contact(address).await {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                self.rotate(
                    archive,
                    Policy::Invite {
                        contact,
                        fingerprint,
                        role,
                        history,
                    },
                )
                .await
            }
            Control::Access {
                archive,
                epoch,
                account,
                role,
                transfer,
            } => {
                self.rotate(
                    archive,
                    Policy::Access {
                        epoch,
                        account,
                        role,
                        transfer,
                    },
                )
                .await
            }
            Control::Remove { archive, address } => {
                self.rotate(archive, Policy::Remove(address)).await
            }
            Control::Rotate { archive } => self.rotate(archive, Policy::Rotate).await,
            Control::Accept {
                stream,
                issuer,
                pin,
                name,
                kind,
            } => self.accept(stream, issuer, pin, name, kind).await,
            Control::Push { registration } => {
                match self.user().push(&registration).await {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                Ok(Response::Done)
            }
            Control::Inventory => {
                let inventory = match self.user().inventory().await {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                Ok(Response::Inventory { inventory })
            }
            Control::Retire {
                archive,
                epoch,
                devices,
            } => {
                self.rotate(archive, Policy::Retire { epoch, devices })
                    .await
            }
            Control::Revoke { device } => {
                if device == self.signer.id {
                    return Err(Error::Integrity);
                }
                match self.user().revoke(device).await {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                Ok(Response::Done)
            }
            _ => Err(Error::Unsupported),
        }
    }
}
