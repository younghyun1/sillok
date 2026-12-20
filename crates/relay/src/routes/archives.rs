//! Small versioned endpoints. Ciphertext and membership changes are authorized independently.

use super::input::{Body, Path, Query};
use super::transfer::{AcceptPage, UploadBody};
use crate::{
    error::{Error, Result},
    repository::{changes::Read, directory::Memberships, session::Principal},
    service::{commands, context::State as App},
};
use axum::{Json, extract::State};
use sillok_wire::{
    directory::{Accept, Admission, ReceiptState},
    membership::{Rotation, Signed},
    protocol::Cursor,
    transfer::{Accepted, Range},
};
use uuid::Uuid;

/// Open a private stream only after the initial signature and owner checks.
pub async fn create(
    State(app): State<App>,
    actor: Principal,
    Body(root, _): Body<Signed>,
) -> Result<Json<()>> {
    match app
        .publish(move |service| commands::create(service, actor, root))
        .await
    {
        Ok(()) => Ok(Json(())),
        Err(error) => Err(error),
    }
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
    match app
        .publish(move |service| commands::rotate(service, actor, id, change))
        .await
    {
        Ok(()) => Ok(Json(())),
        Err(error) => Err(error),
    }
}

/// Return only authorized streams, with their generation and acknowledgement status.
pub async fn heads(
    State(app): State<App>,
    actor: Principal,
) -> Result<impl axum::response::IntoResponse> {
    let items = match app.store.heads(actor, None).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok((
        [(sillok_wire::codec::CAPABILITY, sillok_wire::codec::BINARY)],
        Json(items),
    ))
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
    match app
        .publish(move |service| commands::accept(service, actor, inv))
        .await
    {
        Ok(()) => Ok(Json(())),
        Err(error) => Err(error),
    }
}

/// Verify and commit before emitting the opaque high-water notification.
async fn append(
    app: App,
    actor: Principal,
    id: Uuid,
    body: UploadBody,
    large: bool,
) -> Result<Json<Accepted>> {
    match app
        .publish(move |service| commands::append(service, actor, id, body.0, body.1, large))
        .await
    {
        Ok(value) => Ok(Json(value)),
        Err(error) => Err(error),
    }
}

/// Regular pages are bounded to 512 KiB, including the signed checkpoint.
pub async fn changes(
    State(app): State<App>,
    actor: Principal,
    Path(id): Path<Uuid>,
    body: UploadBody,
) -> Result<Json<Accepted>> {
    append(app, actor, id, body, false).await
}

/// One historical large object only.
pub async fn object(
    State(app): State<App>,
    actor: Principal,
    Path(id): Path<Uuid>,
    body: UploadBody,
) -> Result<Json<Accepted>> {
    append(app, actor, id, body, true).await
}

/// Resume strictly after a committed cursor and up to the chosen high-water mark.
pub async fn page(
    State(app): State<App>,
    actor: Principal,
    Path(id): Path<Uuid>,
    Query(range): Query<Range>,
    AcceptPage(codec): AcceptPage,
) -> Result<impl axum::response::IntoResponse> {
    let read = Read {
        codec,
        actor,
        stream: id,
        range,
    };
    let result = match crate::service::history::page(&app.store, &app.cache, read).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, codec.media_type()),
            (axum::http::header::VARY, "Accept"),
        ],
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
    match app
        .publish(move |service| commands::acknowledge(service, actor, id, cursor))
        .await
    {
        Ok(value) => Ok(Json(value)),
        Err(error) => Err(error),
    }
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
