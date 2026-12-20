//! Directory access and device revocation.

use super::{
    connect::{Pool, acquire},
    model::Principal,
    schema::{account, device, login},
};
use crate::error::{Error, Result};
use diesel::{dsl::now, prelude::*};
use diesel_async::{AsyncConnection, RunQueryDsl};
use sillok_wire::directory::{Address, Contact};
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
pub async fn revoke(pool: &Pool, actor: Principal, id: Uuid) -> Result<()> {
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
        actor.record(cx, None, "revoke").await
    })
    .await
}
