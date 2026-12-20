//! Directory access and device revocation.

use super::{
    connect::{Pool, acquire},
    model::Principal,
    schema::{account, device, endpoint, login, member, retirement},
};
use crate::error::{Error, Result};
use diesel::{dsl::now, prelude::*};
use diesel_async::{AsyncConnection, RunQueryDsl};
use sillok_wire::directory::{Address, Contact, Hold, Installation, Inventory};
use uuid::Uuid;

/// Directory lookup is by unguessable pair only. Approval still requires an independent fingerprint.
pub async fn contact(pool: &Pool, actor: Principal, address: Address) -> Result<Contact> {
    if actor.account != address.account || actor.device != address.device {
        match actor.recent() {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    resolve(pool, address).await
}

/// Internal signature checks already have a device-bound authenticated account.
pub(super) async fn resolve(pool: &Pool, address: Address) -> Result<Contact> {
    let mut cx = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let row = match device::table
        .inner_join(account::table.on(account::account_id.eq(device::device_account_id)))
        .filter(device::device_id.eq(address.device))
        .filter(device::device_account_id.eq(address.account))
        .filter(account::account_enabled)
        .filter(device::device_enabled)
        .select(device::device_identity)
        .first::<Vec<u8>>(&mut cx)
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    drop(cx);
    let identity = match serde_json::from_slice(&row) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(Contact {
        account: address.account,
        identity,
    })
}

/// Revoking a device kills all its current sessions. Archive owners rotate the encrypted keys separately.
pub async fn revoke(pool: &Pool, actor: Principal, id: Uuid) -> Result<Vec<Uuid>> {
    if id == actor.device {
        return Err(Error::Forbidden);
    }
    match actor.recent() {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let mut conn = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    conn.transaction(async |cx| {
        match actor.bind(cx).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let count = match diesel::update(
            device::table
                .find(id)
                .filter(device::device_account_id.eq(actor.account)),
        )
        .set(device::device_enabled.eq(false))
        .execute(cx)
        .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if count != 1 {
            return Err(Error::Forbidden);
        }
        match diesel::update(
            login::table
                .filter(login::login_device_id.eq(id))
                .filter(login::login_revoked.is_null()),
        )
        .set(login::login_revoked.eq(now))
        .execute(cx)
        .await
        {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        // Recheck the device before inserting any grants. Disabled identities cannot be re-enabled.
        match super::scope::retiring(cx, id).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match diesel::delete(endpoint::table.find(id)).execute(cx).await {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let streams = match member::table
            .filter(member::member_device_id.eq(id))
            .filter(member::member_account_id.eq(actor.account))
            .select(member::member_stream_id)
            .order_by(member::member_stream_id)
            .limit(257)
            .load::<Uuid>(cx)
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        // An over-quota account must still be able to revoke. Only the wake list is bounded.
        match member::table
            .filter(member::member_device_id.eq(id))
            .filter(member::member_account_id.eq(actor.account))
            .select((member::member_stream_id, member::member_device_id))
            .insert_into(retirement::table)
            .into_columns((
                retirement::retirement_stream_id,
                retirement::retirement_device_id,
            ))
            .on_conflict_do_nothing()
            .execute(cx)
            .await
        {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match actor.record(cx, None, "revoke").await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(streams)
    })
    .await
}
/// Inspect all active registrations, including devices with no lists. Holds are scoped
/// by the actor's actual device membership. Neither endpoint names nor tokens leave the relay.
pub async fn inventory(pool: &Pool, actor: Principal) -> Result<Inventory> {
    let mut conn = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let result: Result<_> = conn
        .build_transaction()
        .repeatable_read()
        .read_only()
        .run(async |cx| {
            match actor.bind(cx).await {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            let users = match device::table
                .filter(device::device_enabled)
                .filter(device::device_account_id.eq(actor.account))
                .select((
                    device::device_id,
                    device::device_identity,
                    device::device_created,
                ))
                .order_by(device::device_created.desc())
                .limit(49)
                .load::<(Uuid, Vec<u8>, jiff::Timestamp)>(cx)
                .await
            {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let holds = match retirement::table
                .select((
                    retirement::retirement_stream_id,
                    retirement::retirement_device_id,
                ))
                .order_by((
                    retirement::retirement_stream_id,
                    retirement::retirement_device_id,
                ))
                .limit(256 * sillok_wire::membership::DEVICE_LIMIT as i64 + 1)
                .load::<(Uuid, Uuid)>(cx)
                .await
            {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            Ok((users, holds))
        })
        .await;
    drop(conn);
    let (rows, holds) = match result {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut devices = Vec::with_capacity(rows.len());
    for (device, bytes, created) in rows {
        let identity = match serde_json::from_slice::<sillok_wire::device::Identity>(&bytes) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if identity.device != device {
            return Err(Error::Conflict);
        }
        let fingerprint = match identity.fingerprint() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        devices.push(Installation {
            device,
            fingerprint,
            created_ms: created.as_millisecond(),
        });
    }
    let value = Inventory {
        devices,
        holds: holds
            .into_iter()
            .map(|(stream, device)| Hold { stream, device })
            .collect(),
    };
    match value.validate(actor.device) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(value)
}
