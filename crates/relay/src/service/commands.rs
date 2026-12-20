//! Archive and device commands publish only after their repository transaction succeeds.

use super::context::{State, Wake};
use crate::{
    error::{Error, Result},
    repository::{
        changes::Changes,
        directory::{Directory, Memberships},
        session::Principal,
    },
};
use sillok_wire::{
    directory::{Accept, ReceiptState},
    membership::{Rotation, Signed},
    protocol::{Cursor, Hint},
    transfer::{Accepted, Upload},
};
use tokio::sync::SemaphorePermit;
use uuid::Uuid;

/// Keep cryptographic admission in the worker that owns the signature check.
fn verification(app: &State) -> Result<SemaphorePermit<'_>> {
    match app.crypto.try_acquire() {
        Ok(value) => Ok(value),
        Err(_) => Err(Error::Busy),
    }
}

/// The head list is already open on some devices before a new stream exists.
pub(crate) async fn create(app: State, actor: Principal, root: Signed) -> Result<()> {
    let permit = match verification(&app) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match app.store.enroll(actor, root).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    drop(permit);
    app.signal(Wake::Device(actor.device));
    Ok(())
}

/// Wake former members by stream and newly admitted devices by identity.
pub(crate) async fn rotate(app: State, actor: Principal, id: Uuid, change: Rotation) -> Result<()> {
    let permit = match verification(&app) {
        Ok(value) => value,
        Err(error) => return Err(error),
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
    drop(permit);
    app.signal(Wake::Roster(id));
    if next != id {
        app.signal(Wake::Roster(next));
    }
    for device in targets {
        app.signal(Wake::Device(device));
    }
    Ok(())
}

/// A newly active grant can change the visible history for this stream.
pub(crate) async fn accept(app: State, actor: Principal, inv: Accept) -> Result<()> {
    let stream = inv.scope.stream;
    match app.store.accept(actor, inv).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    app.signal(Wake::Roster(stream));
    Ok(())
}

/// Mobile and active clients use the same authoritative commit. The live hint carries no content.
pub(crate) async fn append(
    app: State,
    actor: Principal,
    id: Uuid,
    upload: Upload,
    size: usize,
    large: bool,
) -> Result<Accepted> {
    let permit = match verification(&app) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let (receipt, advanced) = match app.store.append(actor, id, upload, size, large).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    drop(permit);
    if !advanced {
        return Ok(receipt);
    }
    app.signal(Wake::Change(Hint {
        stream: id,
        head: receipt.cursor,
    }));
    if let Some(push) = &app.push {
        push.invalidate(actor, id);
    }
    Ok(receipt)
}

/// Report a newly applied position to other devices without echoing repeated receipts.
pub(crate) async fn acknowledge(
    app: State,
    actor: Principal,
    id: Uuid,
    cursor: Cursor,
) -> Result<ReceiptState> {
    let (state, advanced) = match app.store.acknowledge(actor, id, cursor).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if advanced && state.devices > 1 {
        app.signal(Wake::Applied {
            stream: id,
            source: actor.device,
        });
    }
    Ok(state)
}

/// Large membership changes force a rescan before exhausting the event channel.
pub(crate) async fn revoke(app: State, actor: Principal, device: Uuid) -> Result<()> {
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
    Ok(())
}
