//! Small versioned endpoints. Ciphertext and membership changes are authorized independently.

use super::access::Body;
use crate::{
    error::{Error, Result},
    repository::{
        changes::{Changes, Read},
        directory::Memberships,
        session::Principal,
    },
    service::context::{State as App, Wake},
};
use axum::{
    Json,
    extract::{Path, Query, State},
};
use sillok_wire::{
    directory::{Accept, Admission, Head, ReceiptState},
    membership::{Rotation, Signed},
    protocol::{Cursor, Hint},
    transfer::{Accepted, Range, Upload},
};
use uuid::Uuid;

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
    match app.store.enroll(actor, root).await {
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
    let next = match app.store.rotate(actor, change).await {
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
    let items = match app.store.heads(actor, None).await {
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
    let item = match app.store.admission(actor, id, epoch).await {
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
    match app.store.accept(actor, inv).await {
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
    let result = match app.store.append(actor, id, body.0, body.1, large).await {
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
) -> Result<impl axum::response::IntoResponse> {
    let read = Read {
        actor,
        stream: id,
        range,
    };
    let result = match crate::service::history::page(&app.store, &app.cache, read).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok((
        [(axum::http::header::CONTENT_TYPE, "application/json")],
        result,
    ))
}

/// An applied position is independent of a successful upload receipt.
pub async fn acknowledge(
    State(app): State<App>,
    actor: Principal,
    Path(id): Path<Uuid>,
    Body(cursor, _): Body<Cursor>,
) -> Result<Json<ReceiptState>> {
    let (result, advanced) = match app.store.acknowledge(actor, id, cursor).await {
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
    let proof = match app.store.restoration(actor, id).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(Json(proof))
}
