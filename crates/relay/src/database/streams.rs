//! Authorized heads, immutable membership documents and one-use grant redemption.

use super::{
    connect::{Pool, acquire},
    model::{Access, Principal, Stream},
    schema::{ack, device, member as m, parcel, recovery as r, retirement, roster, stream as s},
};
use crate::error::{Error, Result};
use diesel::{dsl::now, prelude::*};
use diesel_async::{AsyncConnection, RunQueryDsl};
use sillok_wire::{
    directory::{Accept, Admission, Contact, Head},
    protocol::Cursor,
    recovery::Restoration,
};
use uuid::Uuid;

/// Convert a SQL head only after verifying that the joined authorization belongs to this stream.
fn head((stream, access, ack, blocked): (Stream, Access, Option<i64>, bool)) -> Result<Head> {
    let pin = match <[u8; 32]>::try_from(stream.stream_pin.as_slice()) {
        Ok(pin) => pin,
        Err(_) => return Err(Error::Conflict),
    };
    if stream.stream_id != access.member_stream_id || access.member_after > stream.stream_position {
        return Err(Error::Conflict);
    }
    let acknowledged = match ack {
        Some(value) => value,
        None => access.member_after,
    };
    Ok(Head {
        scope: stream.scope(),
        cursor: Cursor {
            generation: stream.stream_generation,
            position: stream.stream_position,
        },
        pin,
        role: access.member_role.into(),
        after: access.member_after,
        since: access.member_since,
        joined: access.member_joined,
        accepted: access.member_accepted,
        acknowledged,
        blocked,
    })
}

/// Single query for all heads, including still-pending scoped invitations.
pub async fn list(pool: &Pool, actor: Principal, filter: Option<Uuid>) -> Result<Vec<Head>> {
    let mut conn = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    conn.transaction(async |cx| {
        match actor.bind(cx).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let mut query = s::table
            .inner_join(m::table.on(m::member_stream_id.eq(s::stream_id)))
            .left_join(
                ack::table.on(ack::ack_stream_id
                    .eq(s::stream_id)
                    .and(ack::ack_device_id.eq(actor.device))),
            )
            .filter(m::member_account_id.eq(actor.account))
            .filter(m::member_device_id.eq(actor.device))
            .select((
                Stream::as_select(),
                Access::as_select(),
                ack::ack_position.nullable(),
                diesel::dsl::exists(
                    retirement::table.filter(retirement::retirement_stream_id.eq(s::stream_id)),
                ),
            ))
            .order(s::stream_id)
            .limit(257)
            .into_boxed();
        if let Some(id) = filter {
            query = query.filter(s::stream_id.eq(id));
        }
        let rows = match query.load::<(Stream, Access, Option<i64>, bool)>(cx).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if rows.len() > 256 {
            return Err(Error::Quota);
        }
        rows.into_iter().map(head).collect()
    })
    .await
}

/// Fetch the public roster and only this device's key packet. No roster before the admitted epoch.
pub async fn admission(pool: &Pool, actor: Principal, id: Uuid, epoch: i64) -> Result<Admission> {
    let mut conn = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    type Record = (Vec<u8>, Option<Vec<u8>>, Uuid, Vec<u8>, Option<Vec<u8>>);
    let result: Result<Record> = conn
        .transaction(async |cx| {
            match actor.bind(cx).await {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            let access = match actor.access(cx, id).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if access.member_since > epoch {
                return Err(Error::Forbidden);
            }
            let row = match roster::table
                .inner_join(device::table.on(device::device_id.eq(roster::roster_owner_id)))
                .left_join(
                    parcel::table.on(parcel::parcel_stream_id
                        .eq(id)
                        .and(parcel::parcel_epoch.eq(epoch))
                        .and(parcel::parcel_device_id.eq(actor.device))),
                )
                .filter(roster::roster_stream_id.eq(id))
                .filter(roster::roster_epoch.eq(epoch))
                .select((
                    roster::roster_body,
                    roster::roster_snapshot,
                    device::device_account_id,
                    device::device_identity,
                    parcel::parcel_body.nullable(),
                ))
                .first::<Record>(cx)
                .await
            {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            Ok(row)
        })
        .await;
    drop(conn);
    let (body, snapshot, account, identity, grant) = match result {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let membership = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let identity = match serde_json::from_slice(&identity) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let grant = match grant.as_deref().map(serde_json::from_slice).transpose() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let snapshot = match snapshot.as_deref().map(serde_json::from_slice).transpose() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(Admission {
        membership,
        issuer: Contact { account, identity },
        grant,
        snapshot,
    })
}

/// An invitation is redeemable once by its intended device at the authenticated current head.
pub async fn accept(pool: &Pool, actor: Principal, request: Accept) -> Result<()> {
    match actor.recent() {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let mut conn = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let id = request.scope.stream;
    conn.transaction(async |cx| {
        match actor.bind(cx).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let stream = match s::table
            .find(id)
            .select(Stream::as_select())
            .for_update()
            .first(cx)
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let access = match actor.access(cx, id).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if stream.scope() != request.scope || stream.stream_pin != request.pin {
            return Err(Error::Stale);
        }
        if access.member_accepted {
            return Err(Error::Conflict);
        }
        let count = match diesel::update(
            parcel::table
                .filter(parcel::parcel_stream_id.eq(id))
                .filter(parcel::parcel_epoch.eq(access.member_joined))
                .filter(parcel::parcel_device_id.eq(actor.device))
                .filter(parcel::parcel_invitation_id.eq(request.id))
                .filter(parcel::parcel_expires.gt(now))
                .filter(parcel::parcel_accepted.is_null()),
        )
        .set(parcel::parcel_accepted.eq(now))
        .execute(cx)
        .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if count != 1 {
            return Err(Error::Forbidden);
        }
        match diesel::update(m::table.find((id, actor.device)))
            .set(m::member_accepted.eq(true))
            .execute(cx)
            .await
        {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match diesel::update(s::table.find(id))
            .set(s::stream_members.eq(s::stream_members + 1))
            .execute(cx)
            .await
        {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        actor.record(cx, Some(id), "accept").await
    })
    .await
}
/// Access to the signed restoration follows normal device, account and member checks.
pub async fn proof(pool: &Pool, actor: Principal, id: Uuid) -> Result<Restoration> {
    let mut cx = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let result: Result<Vec<u8>> = cx
        .transaction(async |cx| {
            match actor.bind(cx).await {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            let member = match actor.access(cx, id).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if !member.member_accepted {
                return Err(Error::Forbidden);
            }
            let row = match r::table
                .inner_join(s::table.on(s::stream_id.eq(r::recovery_stream_id)))
                .filter(r::recovery_stream_id.eq(id))
                .filter(r::recovery_generation_id.eq(s::stream_generation))
                .select(r::recovery_body)
                .first::<Option<Vec<u8>>>(cx)
                .await
            {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            match row {
                Some(value) => Ok(value),
                None => Err(Error::Conflict),
            }
        })
        .await;
    drop(cx);
    let bytes = match result {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let value = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(value)
}
