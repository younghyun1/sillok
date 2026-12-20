//! Short access leases and renewable, device-bound session families with replay detection.

use super::{
    connect::{Pool, acquire},
    model::{Principal, Session as Stored},
    schema::{account, audit, device, login, renewal},
};
use crate::error::{Error, Result};
use diesel::{dsl::now, prelude::*};
use diesel_async::{AsyncConnection, AsyncPgConnection as Pg, RunQueryDsl};
use jiff::{SignedDuration, Timestamp};
use sillok_wire::{
    account::Session,
    authorization::{Renew, secret, valid},
    device::Identity,
};
use uuid::Uuid;

const LEASE: i64 = 15;

/// A raw access or refresh secret is returned once and never stored in PostgreSQL.
fn generate(account: Uuid, device: Uuid, end: Timestamp) -> Result<Session> {
    let access = match secret() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let refresh = match secret() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let expires = match Timestamp::now().checked_add(SignedDuration::from_mins(LEASE)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(Session {
        account,
        device,
        access,
        refresh,
        expires: expires.min(end),
    })
}

/// Keep the used hash until family expiry so an old token can trigger revocation.
async fn remember(conn: &mut Pg, login: Uuid, session: &Session) -> Result<()> {
    let digest = blake3::hash(session.refresh.as_bytes());
    match diesel::insert_into(renewal::table)
        .values((
            renewal::renewal_login_id.eq(login),
            renewal::renewal_digest.eq(digest.as_bytes().as_slice()),
        ))
        .execute(conn)
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// A fresh browser authorization terminates prior sessions for this same installation.
pub async fn create(
    conn: &mut Pg,
    actor: Uuid,
    device: Uuid,
    strong: Timestamp,
) -> Result<Session> {
    let end = match Timestamp::now().checked_add(SignedDuration::from_hours(30 * 24)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let session = match generate(actor, device, end) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match diesel::update(
        login::table
            .filter(login::login_device_id.eq(device))
            .filter(login::login_revoked.is_null()),
    )
    .set(login::login_revoked.eq(now))
    .execute(conn)
    .await
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let access = blake3::hash(session.access.as_bytes());
    let id: Uuid = match diesel::insert_into(login::table)
        .values((
            login::login_device_id.eq(device),
            login::login_access.eq(access.as_bytes().as_slice()),
            login::login_expires.eq(session.expires),
            login::login_strong.eq(strong),
            login::login_end.eq(end),
        ))
        .returning(login::login_id)
        .get_result(conn)
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match remember(conn, id, &session).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match diesel::insert_into(audit::table)
        .values((
            audit::audit_actor_id.eq(actor),
            audit::audit_device_id.eq(device),
            audit::audit_kind.eq("login"),
        ))
        .execute(conn)
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(session)
}

/// Load credentials before expensive proof verification. The transactional check below fences races.
pub async fn refresh(pool: &Pool, request: Renew) -> Result<Session> {
    if !valid(&request.refresh) {
        return Err(Error::Unauthorized);
    }
    let digest = blake3::hash(request.refresh.as_bytes());
    let device = request.device;
    let mut conn = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let row = match renewal::table
        .inner_join(login::table.on(login::login_id.eq(renewal::renewal_login_id)))
        .inner_join(device::table.on(device::device_id.eq(login::login_device_id)))
        .inner_join(account::table.on(account::account_id.eq(device::device_account_id)))
        .filter(renewal::renewal_digest.eq(digest.as_bytes().as_slice()))
        .filter(device::device_id.eq(device))
        .filter(device::device_enabled)
        .filter(account::account_enabled)
        .select((
            account::account_id,
            device::device_identity,
            login::login_id,
            renewal::renewal_id,
        ))
        .first::<(Uuid, Vec<u8>, Uuid, Uuid)>(&mut conn)
        .await
        .optional()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    drop(conn);
    let (actor, bytes, login, token) = match row {
        Some(value) => value,
        None => return Err(Error::Unauthorized),
    };
    let identity: Identity = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match tokio::task::spawn_blocking(move || request.verify(&identity)).await {
        Ok(Ok(())) => {}
        _ => return Err(Error::Unauthorized),
    }
    let mut conn = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let renewed: Result<Option<Session>> = conn
        .transaction(async |cx| {
            let stored = match login::table
                .find(login)
                .for_update()
                .select(Stored::as_select())
                .first(cx)
                .await
            {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if stored.login_end <= Timestamp::now() || stored.login_revoked.is_some() {
                return Err(Error::Unauthorized);
            }
            let changed = match diesel::update(
                renewal::table
                    .find(token)
                    .filter(renewal::renewal_used.is_null()),
            )
            .set(renewal::renewal_used.eq(now))
            .execute(cx)
            .await
            {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if changed != 1 {
                match diesel::update(login::table.find(login))
                    .set(login::login_revoked.eq(now))
                    .execute(cx)
                    .await
                {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                match diesel::insert_into(audit::table)
                    .values((
                        audit::audit_actor_id.eq(actor),
                        audit::audit_device_id.eq(device),
                        audit::audit_kind.eq("reuse"),
                    ))
                    .execute(cx)
                    .await
                {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                return Ok(None);
            }
            let session = match generate(actor, device, stored.login_end) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            match remember(cx, login, &session).await {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            let access = blake3::hash(session.access.as_bytes());
            match diesel::update(login::table.find(login))
                .set((
                    login::login_expires.eq(session.expires),
                    login::login_access.eq(access.as_bytes().as_slice()),
                ))
                .execute(cx)
                .await
            {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            Ok(Some(session))
        })
        .await;
    match renewed {
        Ok(Some(value)) => Ok(value),
        Ok(None) => Err(Error::Unauthorized),
        Err(error) => Err(error),
    }
}

/// Explicit sign-out invalidates both REST and event subscriptions.
pub async fn logout(pool: &Pool, actor: Principal) -> Result<()> {
    let mut conn = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    conn.transaction(async |cx| {
        match actor.bind(cx).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match diesel::update(login::table.find(actor.login))
            .set(login::login_revoked.eq(now))
            .execute(cx)
            .await
        {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        actor.record(cx, None, "logout").await
    })
    .await
}
