//! Serialized epoch changes. Check signatures before grabbing the stream row lock.

use super::{
    connect::{Pool, acquire},
    devices,
    model::{Membership, Principal},
    rotation::{Prepared, install},
    schema::{account, device, stream as s},
    streams,
};
use crate::error::{Error, Result};
use diesel::{dsl::now, prelude::*};
use diesel_async::{AsyncConnection, AsyncPgConnection as Pg, RunQueryDsl};
use jiff::Timestamp;
use sillok_wire::{
    directory::Address,
    membership::{Rotation, Signed},
};
use uuid::Uuid;

/// No client can supply a new identity in a roster unless it already belongs to an enabled account.
async fn registered(cx: &mut Pg, doc: &Signed) -> Result<()> {
    let members = &doc.roster.members;
    let ids: Vec<_> = members.iter().map(|m| m.identity.device).collect();
    let rows = match device::table
        .filter(diesel::dsl::exists(
            account::table
                .filter(account::account_id.eq(device::device_account_id))
                .filter(account::account_enabled),
        ))
        .filter(device::device_id.eq_any(ids))
        .filter(device::device_enabled)
        // A racing revocation either sees this roster when it installs holds, or prevents the grant.
        .order_by(device::device_id)
        .for_share()
        .select((device::device_account_id, device::device_identity))
        .load::<(Uuid, Vec<u8>)>(cx)
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if rows.len() != members.len() {
        return Err(Error::Forbidden);
    }
    for (actor, bytes) in rows {
        let identity: sillok_wire::device::Identity = match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let member = match doc.roster.member(actor, identity.device) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if member.identity != identity {
            return Err(Error::Forbidden);
        }
    }
    Ok(())
}

/// Charge the original creator, under row serialization, before acknowledging any stored bytes.
pub(super) async fn charge(cx: &mut Pg, actor: Uuid, bytes: i64) -> Result<()> {
    if bytes <= 0 {
        return Err(Error::Invalid);
    }
    let count = match diesel::update(
        account::table
            .find(actor)
            .filter(account::account_enabled)
            .filter(account::account_used.le(account::account_quota - bytes)),
    )
    .set(account::account_used.eq(account::account_used + bytes))
    .execute(cx)
    .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if count != 1 {
        return Err(Error::Quota);
    }
    Ok(())
}

/// A new stream starts at position zero and uses a server-generated generation ID.
async fn create(cx: &mut Pg, actor: &Principal, change: &Prepared) -> Result<()> {
    let scope = change.doc.roster.scope;
    match actor.manage(cx, scope.stream).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match diesel::insert_into(s::table)
        .values((
            s::stream_id.eq(scope.stream),
            s::stream_archive_id.eq(scope.archive),
            s::stream_epoch.eq(scope.epoch),
            s::stream_creator_id.eq(actor.account),
            s::stream_bytes.eq(change.size),
            s::stream_pin.eq(&change.pin[..]),
        ))
        .execute(cx)
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match charge(cx, actor.account, change.size).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    actor.record(cx, Some(scope.stream), "create").await
}

/// Genesis is private to one authenticated owner. Subsequent devices require an epoch transition.
pub async fn enroll(pool: &Pool, actor: Principal, doc: Signed) -> Result<()> {
    match actor.recent() {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let owner = match devices::contact(
        pool,
        actor,
        Address {
            account: actor.account,
            device: actor.device,
        },
    )
    .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let change = match tokio::task::spawn_blocking(move || {
        match doc.genesis(actor.account, &owner.identity) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Prepared::new(doc, &[], None)
    })
    .await
    {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => return Err(error),
        Err(_) => return Err(Error::Unavailable),
    };
    let mut conn = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    conn.transaction(async |cx| {
        match actor.bind(cx).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match registered(cx, &change.doc).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match create(cx, &actor, &change).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        install(cx, &change, actor.device, false).await
    })
    .await
}

/// Verify against a prior trusted roster, then recheck that exact pin and head inside the commit.
pub async fn rotate(pool: &Pool, actor: Principal, change: Rotation) -> Result<Uuid> {
    match actor.recent() {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let next = change.membership.roster.scope;
    let previous = match change.membership.roster.parent {
        Some(scope) => scope,
        None => return Err(Error::Invalid),
    };
    if change.membership.roster.owner != actor.device {
        return Err(Error::Forbidden);
    }
    let prior = match streams::admission(pool, actor, previous.stream, previous.epoch).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let prepared = match tokio::task::spawn_blocking(move || {
        let before = &prior.membership;
        match change.verify(
            before,
            actor.account,
            change.membership.roster.position,
            Timestamp::now(),
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Prepared::new(change.membership, &change.grants, change.snapshot.as_ref())
    })
    .await
    {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => return Err(error),
        Err(_) => return Err(Error::Unavailable),
    };
    let mut conn = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    conn.transaction(async |cx| {
        let (stream, access) = match actor.lock(cx, previous.stream).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if access.member_role != Membership::Owner
            || stream.scope() != previous
            || stream.stream_pin != prepared.doc.roster.previous
        {
            return Err(Error::Stale);
        }
        match registered(cx, &prepared.doc).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let same = previous.stream == next.stream;
        if same {
            if stream.stream_position != prepared.doc.roster.position {
                return Err(Error::Stale);
            }
            match actor.manage(cx, next.stream).await {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            match charge(cx, stream.stream_creator_id, prepared.size).await {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            match diesel::update(s::table.find(next.stream))
                .set((
                    s::stream_epoch.eq(next.epoch),
                    s::stream_bytes.eq(s::stream_bytes + prepared.size),
                    s::stream_pin.eq(&prepared.pin[..]),
                    s::stream_updated.eq(now),
                ))
                .execute(cx)
                .await
            {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            match actor.record(cx, Some(next.stream), "rotate").await {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        } else {
            match create(cx, &actor, &prepared).await {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        match install(cx, &prepared, actor.device, same).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(next.stream)
    })
    .await
}
