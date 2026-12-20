//! Small versioned endpoints. Ciphertext and membership changes are authorized independently.

use super::access::Body;
use crate::{
    database::{
        accounts, ack, append, connect, devices, membership, model::Principal, pages, streams,
    },
    error::{Error, Result},
    service::context::{State as App, Wake},
};
use axum::{
    Json,
    extract::{Path, Query, State},
};
use serde::Deserialize;
use sillok_wire::{
    directory::{Accept, Address, Admission, Contact, Head, ReceiptState},
    membership::{Rotation, Signed},
    protocol::{Cursor, Hint},
    transfer::{Accepted, Delivery, Range, Upload},
};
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
    let mut cx = match connect::acquire(&app.pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let token = match accounts::issue(&mut cx, false, subject).await {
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
    let contact = match devices::contact(&app.pool, actor, address).await {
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
    let value = match devices::inventory(&app.pool, actor).await {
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
    let streams = match devices::revoke(&app.pool, actor, device).await {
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

/// Open a private stream only after the initial signature and owner checks.
pub async fn create(
    State(app): State<App>,
    actor: Principal,
    Body(root, _): Body<Signed>,
) -> Result<Json<()>> {
    let _permit = match app.crypto.try_acquire() {
        Ok(value) => value,
        Err(_) => return Err(Error::Busy),
    };
    let id = root.roster.scope.stream;
    match membership::enroll(&app.pool, actor, root).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    app.signal(Wake::Roster(id));
    Ok(Json(()))
}

/// A transition locks its parent. New cohorts receive distinct keys and physical streams.
pub async fn rotate(
    State(app): State<App>,
    actor: Principal,
    Path(id): Path<Uuid>,
    Body(change, _): Body<Rotation>,
) -> Result<Json<()>> {
    if change
        .membership
        .roster
        .parent
        .is_none_or(|s| s.stream != id)
    {
        return Err(Error::Invalid);
    }
    let _permit = match app.crypto.try_acquire() {
        Ok(value) => value,
        Err(_) => return Err(Error::Busy),
    };
    let targets: Vec<_> = change
        .membership
        .roster
        .members
        .iter()
        .map(|v| v.identity.device)
        .collect();
    let next = match membership::rotate(&app.pool, actor, change).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    app.signal(Wake::Roster(id));
    if next != id {
        app.signal(Wake::Roster(next));
    }
    for device in targets {
        app.signal(Wake::Device(device));
    }
    Ok(Json(()))
}

/// Return only authorized streams, with their generation and acknowledgement status.
pub async fn heads(State(app): State<App>, actor: Principal) -> Result<Json<Vec<Head>>> {
    let items = match streams::list(&app.pool, actor, None).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(Json(items))
}

/// Pending users receive the signed admission packet for their own device.
pub async fn admission(
    State(app): State<App>,
    actor: Principal,
    Path((id, epoch)): Path<(Uuid, i64)>,
) -> Result<Json<Admission>> {
    let item = match streams::admission(&app.pool, actor, id, epoch).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(Json(item))
}

/// Redeem a verified invitation after a deliberate history and issuer review.
pub async fn accept(
    State(app): State<App>,
    actor: Principal,
    Body(inv, _): Body<Accept>,
) -> Result<Json<()>> {
    let stream = inv.scope.stream;
    match streams::accept(&app.pool, actor, inv).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    app.signal(Wake::Roster(stream));
    Ok(Json(()))
}

/// Verify and commit before emitting the opaque high-water notification.
async fn append(
    app: App,
    actor: Principal,
    id: Uuid,
    body: Body<Upload>,
    large: bool,
) -> Result<Json<Accepted>> {
    let _permit = match app.crypto.try_acquire() {
        Ok(value) => value,
        Err(_) => return Err(Error::Busy),
    };
    let result = match append::append(&app.pool, actor, id, body.0, body.1, large).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    app.signal(Wake::Change(Hint {
        stream: id,
        head: result.cursor,
    }));
    if let Some(push) = &app.push {
        push.invalidate(actor, id);
    }
    Ok(Json(result))
}

/// Regular pages are bounded to 512 KiB, including the signed checkpoint.
pub async fn changes(
    State(app): State<App>,
    actor: Principal,
    Path(id): Path<Uuid>,
    body: Body<Upload>,
) -> Result<Json<Accepted>> {
    append(app, actor, id, body, false).await
}

/// One historical large object only.
pub async fn object(
    State(app): State<App>,
    actor: Principal,
    Path(id): Path<Uuid>,
    body: Body<Upload>,
) -> Result<Json<Accepted>> {
    append(app, actor, id, body, true).await
}

/// Resume strictly after a committed cursor and up to the chosen high-water mark.
pub async fn page(
    State(app): State<App>,
    actor: Principal,
    Path(id): Path<Uuid>,
    Query(range): Query<Range>,
) -> Result<Json<Delivery>> {
    let result = match pages::page(&app.pool, actor, id, range).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(Json(result))
}

/// An applied position is independent of a successful upload receipt.
pub async fn acknowledge(
    State(app): State<App>,
    actor: Principal,
    Path(id): Path<Uuid>,
    Body(cursor, _): Body<Cursor>,
) -> Result<Json<ReceiptState>> {
    let (result, advanced) = match ack::acknowledge(&app.pool, actor, id, cursor).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if advanced && result.devices > 1 {
        app.signal(Wake::Applied {
            stream: id,
            source: actor.device,
        });
    }
    Ok(Json(result))
}
/// Read only the latest complete owner-signed generation change for this scope.
pub async fn recovery(
    State(app): State<App>,
    actor: Principal,
    Path(id): Path<Uuid>,
) -> Result<Json<sillok_wire::recovery::Restoration>> {
    let proof = match streams::proof(&app.pool, actor, id).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(Json(proof))
}
