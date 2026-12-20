//! One-use enrollment and local account logins. A registered device has no archive grants.

use super::{
    connect::{Pool, acquire},
    schema::{account, audit, device, enrollment},
    sessions,
};
use crate::{
    error::{Error, Result},
    identity::credential::Grant,
};
use diesel::{dsl::now, prelude::*};
use diesel_async::{AsyncConnection, AsyncPgConnection as Pg, RunQueryDsl};
use jiff::{SignedDuration, Timestamp};
use sillok_wire::{
    account::Session,
    authorization::{Exchange, secret, valid},
};
use uuid::Uuid;

/// The offline initialization command may create exactly one administrative enrollment.
/// Replacing an expired unconsumed bootstrap is allowed before the first account exists.
pub async fn issue(conn: &mut Pg, admin: bool, identity: Option<[u8; 32]>) -> Result<String> {
    if admin {
        let count: i64 = match account::table.count().get_result(conn).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if count != 0 {
            return Err(Error::Forbidden);
        }
        match diesel::delete(
            enrollment::table
                .filter(enrollment::enrollment_admin)
                .filter(enrollment::enrollment_used.is_null())
                .filter(enrollment::enrollment_expires.le(now)),
        )
        .execute(conn)
        .await
        {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    let token = match secret() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let hash = blake3::hash(token.as_bytes());
    let expires = match Timestamp::now().checked_add(SignedDuration::from_hours(if admin {
        1
    } else {
        24
    })) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match diesel::insert_into(enrollment::table)
        .values((
            enrollment::enrollment_digest.eq(hash.as_bytes().as_slice()),
            enrollment::enrollment_admin.eq(admin),
            enrollment::enrollment_subject.eq(identity.as_ref().map(|v| v.as_slice())),
            enrollment::enrollment_expires.eq(expires),
        ))
        .execute(conn)
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(token)
}

/// A token is consumed in the same transaction as the new account and first device.
async fn admit(conn: &mut Pg, hash: &[u8], exchange: &Exchange) -> Result<Uuid> {
    let token = match exchange.invite.as_deref() {
        Some(value) if valid(value) => value,
        _ => return Err(Error::Unauthorized),
    };
    let digest = blake3::hash(token.as_bytes());
    let approved = match diesel::update(
        enrollment::table
            .filter(enrollment::enrollment_digest.eq(digest.as_bytes().as_slice()))
            .filter(
                enrollment::enrollment_subject
                    .is_null()
                    .or(enrollment::enrollment_subject.eq(hash)),
            )
            .filter(enrollment::enrollment_expires.gt(now))
            .filter(enrollment::enrollment_used.is_null()),
    )
    .set(enrollment::enrollment_used.eq(now))
    .returning(enrollment::enrollment_admin)
    .get_result::<bool>(conn)
    .await
    .optional()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let admin = match approved {
        Some(value) => value,
        None => return Err(Error::Unauthorized),
    };
    match diesel::insert_into(account::table)
        .values((
            account::account_id.eq(exchange.actor),
            account::account_subject.eq(hash),
            account::account_admin.eq(admin),
        ))
        .execute(conn)
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match diesel::insert_into(audit::table)
        .values((
            audit::audit_actor_id.eq(exchange.actor),
            audit::audit_kind.eq("admit"),
        ))
        .execute(conn)
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(exchange.actor)
}

/// An existing device cannot silently change its public keys or move between accounts.
pub async fn sign_in(pool: &Pool, grant: Grant, exchange: &Exchange) -> Result<Session> {
    let identity = match serde_json::to_vec(&exchange.device) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let id = exchange.device.device;
    let Grant {
        user,
        strong,
        initial,
    } = grant;
    let subject = user.subject;
    let mut conn = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    conn.transaction(async |cx| {
        let existing = match account::table
            .filter(account::account_subject.eq(&subject[..]))
            .select((account::account_id, account::account_enabled))
            .for_update()
            .first::<(Uuid, bool)>(cx)
            .await
            .optional()
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let actor = match (existing, initial) {
            (Some((actor, true)), None) if exchange.invite.is_none() => {
                match super::security::current(cx, user, actor).await {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                actor
            }
            (None, Some(bundle)) => {
                let actor = match admit(cx, &subject, exchange).await {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                match super::security::create(cx, actor, user, bundle).await {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                actor
            }
            _ => return Err(Error::Unauthorized),
        };
        let found = match device::table
            .find(id)
            .select((
                device::device_account_id,
                device::device_identity,
                device::device_enabled,
            ))
            .for_update()
            .first::<(Uuid, Vec<u8>, bool)>(cx)
            .await
            .optional()
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match found {
            Some((a, bytes, true)) if a == actor && bytes == identity => {}
            Some(_) => return Err(Error::Unauthorized),
            None => {
                let count: i64 = match device::table
                    .filter(device::device_account_id.eq(actor))
                    .filter(device::device_enabled)
                    .count()
                    .get_result(cx)
                    .await
                {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                if count >= 48 {
                    return Err(Error::Quota);
                }
                match diesel::insert_into(device::table)
                    .values((
                        device::device_id.eq(id),
                        device::device_account_id.eq(actor),
                        device::device_identity.eq(&identity),
                    ))
                    .execute(cx)
                    .await
                {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
            }
        }
        sessions::create(cx, actor, id, strong).await
    })
    .await
}
