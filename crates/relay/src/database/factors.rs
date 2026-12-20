//! Account factor lookup and one-use verification. Never hold a connection during a password hash.
use super::{
    connect::{Pool, acquire},
    schema::{account as a, authenticator as p, backup_code as b, enrollment as e, passkey as k},
};
use crate::{
    error::{Error, Result},
    identity::credential::{Identity, Methods},
};
use diesel::{dsl::now, prelude::*};
use diesel_async::{AsyncConnection, RunQueryDsl};
use uuid::Uuid;

/// Sealed verifiers leave the pool before any Argon2 allocation.
pub struct Stored {
    pub user: Identity,
    pub verifier: Option<Vec<u8>>,
    pub seed: Option<Vec<u8>>,
}

/// Check availability before admitting expensive work. Redemption locks and rechecks the original.
pub async fn eligible(pool: &Pool, digest: &[u8; 32], subject: &[u8; 32]) -> Result<()> {
    let mut cx = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let issued = e::table
        .filter(e::enrollment_digest.eq(&digest[..]))
        .filter(
            e::enrollment_subject
                .is_null()
                .or(e::enrollment_subject.eq(&subject[..])),
        )
        .filter(e::enrollment_expires.gt(now))
        .filter(e::enrollment_used.is_null());
    let known = a::table.filter(a::account_subject.eq(&subject[..]));
    let (available, exists) =
        match diesel::select((diesel::dsl::exists(issued), diesel::dsl::exists(known)))
            .get_result::<(bool, bool)>(&mut cx)
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
    if available && !exists {
        Ok(())
    } else {
        Err(Error::Unauthorized)
    }
}

/// The keyed name never leaves the authentication boundary.
pub async fn lookup(pool: &Pool, subject: [u8; 32]) -> Result<Option<Stored>> {
    let mut cx = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    type Row = (Uuid, i64, Option<Vec<u8>>, Option<Vec<u8>>);
    let row = match a::table
        .inner_join(p::table.on(a::account_id.eq(p::authenticator_account_id)))
        .filter(a::account_subject.eq(&subject[..]))
        .filter(a::account_enabled)
        .select((
            p::authenticator_id,
            p::authenticator_version,
            p::authenticator_password,
            p::authenticator_otp,
        ))
        .first::<Row>(&mut cx)
        .await
        .optional()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(row.map(|(handle, version, verifier, seed)| Stored {
        user: Identity {
            handle,
            subject,
            version,
        },
        verifier,
        seed,
    }))
}

/// Resolve exactly one resident key with its user handle. Return a constant-size identifier.
pub async fn key(
    pool: &Pool,
    handle: Uuid,
    digest: &[u8; 32],
) -> Result<(Identity, Uuid, Vec<u8>)> {
    let mut cx = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let row = match p::table
        .inner_join(a::table.on(a::account_id.eq(p::authenticator_account_id)))
        .inner_join(k::table.on(k::passkey_authenticator_id.eq(p::authenticator_id)))
        .filter(p::authenticator_id.eq(handle))
        .filter(a::account_enabled)
        .filter(k::passkey_digest.eq(&digest[..]))
        .select((
            a::account_subject,
            p::authenticator_version,
            k::passkey_id,
            k::passkey_credential,
        ))
        .first::<(Vec<u8>, i64, Uuid, Vec<u8>)>(&mut cx)
        .await
        .optional()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Some((raw, version, id, sealed)) = row else {
        return Err(Error::Unauthorized);
    };
    let subject = match raw.try_into() {
        Ok(value) => value,
        Err(_) => return Err(Error::Unauthorized),
    };
    Ok((
        Identity {
            handle,
            subject,
            version,
        },
        id,
        sealed,
    ))
}

/// Persist new signature counter and backup state with compare-and-swap.
pub async fn update_key(pool: &Pool, id: Uuid, original: Vec<u8>, next: Vec<u8>) -> Result<()> {
    let mut cx = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let count = match diesel::update(k::table.find(id).filter(k::passkey_credential.eq(original)))
        .set(k::passkey_credential.eq(next))
        .execute(&mut cx)
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if count == 1 {
        Ok(())
    } else {
        Err(Error::Unauthorized)
    }
}

/// Only a strictly later TOTP step can complete. A password upgrade is part of that same write.
pub async fn consume(
    pool: &Pool,
    user: Identity,
    step: i64,
    upgrade: Option<Vec<u8>>,
) -> Result<()> {
    let mut cx = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let count = match diesel::update(
        p::table
            .find(user.handle)
            .filter(p::authenticator_version.eq(user.version))
            .filter(p::authenticator_step.lt(step)),
    )
    .set((
        p::authenticator_step.eq(step),
        upgrade.map(|v| p::authenticator_password.eq(v)),
    ))
    .execute(&mut cx)
    .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if count == 1 {
        Ok(())
    } else {
        Err(Error::Unauthorized)
    }
}

/// A missing code or repeated pair rolls back the whole claim. Keep stale reset tickets out.
pub async fn recover(pool: &Pool, user: Identity, codes: &[[u8; 32]]) -> Result<()> {
    let mut cx = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    cx.transaction(async |tx| {
        match super::security::lock(tx, user).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let claimed: Vec<_> = codes.iter().map(|v| v.as_slice()).collect();
        let count = match diesel::delete(
            b::table
                .filter(b::backup_code_authenticator_id.eq(user.handle))
                .filter(b::backup_code_digest.eq_any(claimed)),
        )
        .execute(tx)
        .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if count != codes.len() || count == 0 {
            return Err(Error::Unauthorized);
        }
        Ok(())
    })
    .await
}

/// Only the account owner sees which factors they can remove.
pub async fn methods(pool: &Pool, user: Identity) -> Result<Methods> {
    let mut cx = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let password = match p::table
        .find(user.handle)
        .filter(p::authenticator_version.eq(user.version))
        .select(p::authenticator_password.is_not_null())
        .first::<bool>(&mut cx)
        .await
        .optional()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Some(password) = password else {
        return Err(Error::Unauthorized);
    };
    let keys = match k::table
        .filter(k::passkey_authenticator_id.eq(user.handle))
        .order(k::passkey_created.asc())
        .select((k::passkey_id, k::passkey_created))
        .limit(8)
        .load(&mut cx)
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(Methods { password, keys })
}

/// Registration excludes all existing credentials, including credentials from the same authenticator.
pub async fn existing_keys(pool: &Pool, user: Identity) -> Result<Vec<Vec<u8>>> {
    let mut cx = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let rows = match k::table
        .filter(k::passkey_authenticator_id.eq(user.handle))
        .select(k::passkey_credential)
        .limit(8)
        .load(&mut cx)
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(rows)
}
