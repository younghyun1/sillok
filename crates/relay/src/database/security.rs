//! Serialize factor replacement with pending logins, session revocation and the security log.
use super::{
    connect::{Pool, acquire},
    schema::{
        account as a, audit, authenticator as p, backup_code as b, device, login, passkey as k,
    },
};
use crate::{
    error::{Error, Result},
    identity::credential::{Bundle, Change, CodeSet, Factor, Identity},
};
use diesel::{dsl::now, prelude::*};
use diesel_async::{AsyncConnection, AsyncPgConnection as Pg, RunQueryDsl};
use uuid::Uuid;

/// Lock accounts first, just as for sign-in. Never trust a version from a browser.
pub(super) async fn lock(tx: &mut Pg, user: Identity) -> Result<Uuid> {
    let account = match a::table
        .filter(a::account_subject.eq(&user.subject[..]))
        .filter(a::account_enabled)
        .select(a::account_id)
        .for_update()
        .first::<Uuid>(tx)
        .await
        .optional()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Some(actor) = account else {
        return Err(Error::Unauthorized);
    };
    match current(tx, user, actor).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(actor)
}

/// Recheck a short-lived grant under the account lock, including concurrent resets.
pub(super) async fn current(tx: &mut Pg, user: Identity, actor: Uuid) -> Result<()> {
    let valid = match p::table
        .find(user.handle)
        .filter(p::authenticator_account_id.eq(actor))
        .filter(p::authenticator_version.eq(user.version))
        .select(p::authenticator_id)
        .for_update()
        .first::<Uuid>(tx)
        .await
        .optional()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if valid.is_some() {
        Ok(())
    } else {
        Err(Error::Unauthorized)
    }
}

/// New credentials are not visible until account, invitation, device and session commit together.
pub(super) async fn create(
    tx: &mut Pg,
    actor: Uuid,
    user: Identity,
    initial: Bundle,
) -> Result<()> {
    match diesel::insert_into(p::table)
        .values((
            p::authenticator_id.eq(user.handle),
            p::authenticator_account_id.eq(actor),
        ))
        .execute(tx)
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match add(tx, user.handle, initial.factor).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    rotate_codes(tx, user.handle, initial.codes).await
}

/// Recovery always replaces the full set. Codes are random 128-bit values stored only as keyed hashes.
async fn rotate_codes(tx: &mut Pg, handle: Uuid, codes: CodeSet) -> Result<()> {
    if codes.len() != 10 {
        return Err(Error::Invalid);
    }
    match diesel::delete(b::table.filter(b::backup_code_authenticator_id.eq(handle)))
        .execute(tx)
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let rows: Vec<_> = codes
        .iter()
        .map(|code| {
            (
                b::backup_code_authenticator_id.eq(handle),
                b::backup_code_digest.eq(&code[..]),
            )
        })
        .collect();
    match diesel::insert_into(b::table)
        .values(&rows)
        .execute(tx)
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// A new passkey has a distinct lookup index. Password replacement requires a verified new TOTP.
async fn add(tx: &mut Pg, handle: Uuid, factor: Factor) -> Result<()> {
    match factor {
        Factor::Password(password) => {
            match diesel::update(p::table.find(handle))
                .set((
                    p::authenticator_password.eq(password.verifier),
                    p::authenticator_otp.eq(password.seed),
                    p::authenticator_step.eq(password.step),
                ))
                .execute(tx)
                .await
            {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Factor::Passkey(record) => {
            let count = match k::table
                .filter(k::passkey_authenticator_id.eq(handle))
                .count()
                .get_result::<i64>(tx)
                .await
            {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if count >= 8 {
                return Err(Error::Quota);
            }
            match diesel::insert_into(k::table)
                .values((
                    k::passkey_authenticator_id.eq(handle),
                    k::passkey_digest.eq(&record.digest[..]),
                    k::passkey_credential.eq(record.sealed),
                ))
                .execute(tx)
                .await
            {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
    Ok(())
}

/// A passkey-only account has no residual password verifier or TOTP seed.
async fn clear_password(tx: &mut Pg, handle: Uuid) -> Result<()> {
    match diesel::update(p::table.find(handle))
        .set((
            p::authenticator_password.eq(None::<Vec<u8>>),
            p::authenticator_otp.eq(None::<Vec<u8>>),
            p::authenticator_step.eq(None::<i64>),
        ))
        .execute(tx)
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Removing the last usable method must roll back rather than strand the account.
async fn apply(tx: &mut Pg, handle: Uuid, change: Change) -> Result<()> {
    match change {
        Change::Add(factor) => return add(tx, handle, factor).await,
        Change::Rotate(codes) => return rotate_codes(tx, handle, codes).await,
        Change::EndSessions => return Ok(()),
        Change::Reset(bundle) => {
            match diesel::delete(k::table.filter(k::passkey_authenticator_id.eq(handle)))
                .execute(tx)
                .await
            {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            match clear_password(tx, handle).await {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            match add(tx, handle, bundle.factor).await {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            return rotate_codes(tx, handle, bundle.codes).await;
        }
        Change::DisablePassword => match clear_password(tx, handle).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        },
        Change::Remove(id) => {
            let count = match diesel::delete(
                k::table
                    .find(id)
                    .filter(k::passkey_authenticator_id.eq(handle)),
            )
            .execute(tx)
            .await
            {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if count != 1 {
                return Err(Error::Invalid);
            }
        }
    }
    let registered = k::table.filter(k::passkey_authenticator_id.eq(handle));
    let usable = match p::table
        .find(handle)
        .select(
            p::authenticator_password
                .is_not_null()
                .or(diesel::dsl::exists(registered)),
        )
        .first::<bool>(tx)
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if usable { Ok(()) } else { Err(Error::Invalid) }
}

/// Rotate the authorization version and revoke device logins without changing any archive key.
pub async fn change(pool: &Pool, user: Identity, change: Change) -> Result<Uuid> {
    let mut cx = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    cx.transaction(async |tx| {
        let actor = match lock(tx, user).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let kind = if matches!(&change, Change::Reset(_)) {
            "recover"
        } else {
            "credentials"
        };
        match apply(tx, user.handle, change).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match diesel::update(p::table.find(user.handle))
            .set(p::authenticator_version.eq(p::authenticator_version + 1))
            .execute(tx)
            .await
        {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let devices = device::table
            .filter(device::device_account_id.eq(actor))
            .select(device::device_id);
        match diesel::update(
            login::table
                .filter(login::login_device_id.eq_any(devices))
                .filter(login::login_revoked.is_null()),
        )
        .set(login::login_revoked.eq(now))
        .execute(tx)
        .await
        {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match diesel::insert_into(audit::table)
            .values((audit::audit_actor_id.eq(actor), audit::audit_kind.eq(kind)))
            .execute(tx)
            .await
        {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(actor)
    })
    .await
}
