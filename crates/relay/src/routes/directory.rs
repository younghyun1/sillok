//! Account invitations and the authenticated device directory.
use super::access::Body;
use crate::{
    error::{Error, Result},
    repository::{directory::Directory, session::Principal},
    service::context::{State as App, Wake},
};
use axum::{
    Json,
    extract::{Path, State},
};
use serde::Deserialize;
use sillok_wire::directory::{Address, Contact};
use uuid::Uuid;
/// Server administrators can invite an account, never reveal its content keys.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestInvite {
    pub subject: Option<String>,
}

/// One-use registration is disabled except for a recently authenticated administrator.
pub async fn invite(
    State(app): State<App>,
    actor: Principal,
    Body(input, _): Body<RequestInvite>,
) -> Result<Json<String>> {
    match actor.recent() {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    if !actor.admin {
        return Err(Error::Forbidden);
    }
    let subject = match input.subject {
        Some(value) if !value.is_empty() && value.len() <= 255 => {
            let name = match crate::identity::gate::Gate::name(value) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            Some(app.gate.keys.subject(&name))
        }
        Some(_) => return Err(Error::Invalid),
        None => None,
    };
    let token = match app.store.invite(actor, subject).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(Json(token))
}

/// Account and device handles must both match. No directory enumeration route exists.
pub async fn contact(
    State(app): State<App>,
    actor: Principal,
    Body(address, _): Body<Address>,
) -> Result<Json<Contact>> {
    let contact = match app.store.contact(actor, address).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(Json(contact))
}

/// Return only this user's active installations and outstanding membership holds.
pub async fn inventory(
    State(app): State<App>,
    actor: Principal,
) -> Result<Json<sillok_wire::directory::Inventory>> {
    let value = match app.store.inventory(actor).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(Json(value))
}

/// A revoked installation immediately loses service access.
pub async fn revoke(
    State(app): State<App>,
    actor: Principal,
    Path(device): Path<Uuid>,
) -> Result<Json<()>> {
    let streams = match app.store.revoke(actor, device).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if streams.len() > 256 {
        app.signal(Wake::All);
    } else {
        for id in streams {
            app.signal(Wake::Roster(id));
        }
    }
    app.signal(Wake::Device(device));
    Ok(Json(()))
}
