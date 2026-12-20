//! Account, device and access changes. A web login never accepts an external service origin.
use crate::{
    admission::{Grant, Join},
    bindings::decode,
    error::{Error, Result},
    flow::{Flow, Next, done},
};
use data_encoding::BASE64URL_NOPAD;
use jiff::Timestamp;
use sillok::{
    local::network::{Control, Response},
    vault::{profile::Vault, replica::sharing::Policy},
};
use sillok_wire::{directory::Contact, web::WebSession};
use uuid::Uuid;

pub(crate) enum Account {
    Browser,
    Login,
    Logout,
    Inventory,
    Device(Box<Control>),
    Invite,
    Published(Response),
    Empty,
}

impl Flow {
    /// Every service action selects a fixed endpoint. Shared archives always use verified fingerprints.
    pub fn start(&mut self, vault: &mut Vault, command: Control) -> Result<String> {
        match command {
            Control::Publish { archive } => {
                let root = match vault.genesis(archive) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                let pin = match root.pin() {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                let result = Response::Published {
                    scope: root.roster.scope,
                    pin: BASE64URL_NOPAD.encode(&pin),
                };
                self.post(
                    "streams",
                    &root,
                    256,
                    Next::Account(Account::Published(result)),
                )
            }
            Control::Contact { address } | Control::Invite { address, .. } => self.post(
                "devices/contact",
                &address,
                24576,
                Next::Account(Account::Device(Box::new(command))),
            ),
            Control::Inventory => self.get(
                "devices",
                2 * 1024 * 1024,
                Next::Account(Account::Inventory),
            ),
            Control::Retire {
                archive,
                epoch,
                devices,
            } => self.rotate(vault, archive, Policy::Retire { epoch, devices }),
            Control::Rotate { archive } => self.rotate(vault, archive, Policy::Rotate),
            Control::Access {
                archive,
                epoch,
                account,
                role,
                transfer,
            } => self.rotate(
                vault,
                archive,
                Policy::Access {
                    epoch,
                    account,
                    role,
                    transfer,
                },
            ),
            Control::Remove { archive, address } => {
                self.rotate(vault, archive, Policy::Remove(address))
            }
            Control::Accept {
                stream,
                issuer,
                pin,
                name,
                kind,
            } => {
                let join = Join {
                    stream,
                    issuer,
                    pin,
                    name,
                    kind,
                };
                self.get(
                    "streams",
                    256 * 1024,
                    Next::Grant(Box::new(Grant::Find(join))),
                )
            }
            Control::Push { registration } => {
                self.post("push", &registration, 256, Next::Account(Account::Empty))
            }
            Control::InviteAccount { subject } => self.post(
                "accounts/invite",
                &serde_json::json!({"subject":subject}),
                2048,
                Next::Account(Account::Invite),
            ),
            Control::Revoke { device } if device != vault.device() => self.issue(
                &format!("devices/{device}"),
                "DELETE",
                None,
                256,
                Next::Account(Account::Empty),
            ),
            Control::SignOut => self.post("auth/logout", &(), 256, Next::Account(Account::Logout)),
            _ => Err(Error::Invalid),
        }
    }

    /// Stage the locally signed change before any grant can leave the worker.
    fn rotate(&mut self, vault: &mut Vault, id: Uuid, policy: Policy) -> Result<String> {
        let change = match vault.change(id, policy, Timestamp::now()) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let signed = match change.sign(vault.signer()) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let rotation = match vault.stage_change(signed) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let Some(parent) = rotation.membership.roster.parent else {
            return Err(Error::Trust);
        };
        let pin = match rotation.membership.pin() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let result = Response::Published {
            scope: rotation.membership.roster.scope,
            pin: BASE64URL_NOPAD.encode(&pin),
        };
        self.post(
            &format!("streams/{}/rotate", parent.stream),
            &rotation,
            256,
            Next::Account(Account::Published(result)),
        )
    }

    /// Enforce identity and type constraints before applying a reply.
    pub fn account(
        &mut self,
        vault: &mut Vault,
        next: Account,
        body: &str,
        origin: &str,
    ) -> Result<String> {
        match next {
            Account::Inventory => {
                let inventory = match decode::<sillok_wire::directory::Inventory>(body) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                match inventory.validate(vault.device()) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                done(Response::Inventory { inventory }, false)
            }
            Account::Browser => {
                let url = match decode(body) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                let Some(pending) = &self.login else {
                    return Err(Error::Login);
                };
                if url != format!("{origin}/signin/#{}", pending.state) {
                    return Err(Error::Trust);
                }
                done(Response::Browser { url }, false)
            }
            Account::Login => {
                let session: WebSession = match decode(body) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                if session.expires <= Timestamp::now()
                    || !sillok_wire::authorization::valid(&session.challenge)
                {
                    return Err(Error::Login);
                }
                match vault.save_session(origin, false, &session) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                done(Response::Done, true)
            }
            Account::Invite => {
                let token = match decode(body) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                done(Response::Enrollment { token }, false)
            }
            Account::Device(command) => {
                let contact: Contact = match decode(body) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                let requested = match &*command {
                    Control::Contact { address } | Control::Invite { address, .. } => *address,
                    _ => return Err(Error::Invalid),
                };
                if requested.account != contact.account
                    || requested.device != contact.identity.device
                {
                    return Err(Error::Trust);
                }
                match *command {
                    Control::Invite {
                        archive,
                        fingerprint,
                        role,
                        history,
                        ..
                    } => self.rotate(
                        vault,
                        archive,
                        Policy::Invite {
                            contact,
                            fingerprint,
                            role,
                            history,
                        },
                    ),
                    _ => {
                        let fingerprint = match contact.identity.fingerprint() {
                            Ok(value) => value,
                            Err(error) => return Err(error.into()),
                        };
                        done(
                            Response::Contact {
                                address: requested,
                                fingerprint,
                            },
                            false,
                        )
                    }
                }
            }
            Account::Logout => {
                match decode::<()>(body) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                match vault.forget_session() {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                done(Response::Done, false)
            }
            Account::Published(response) => {
                match decode::<()>(body) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                done(response, true)
            }
            Account::Empty => {
                match decode::<()>(body) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                done(Response::Done, false)
            }
        }
    }
}
