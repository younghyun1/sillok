//! Bind a database to one independent account wrapping key before accepting sign-ins.

use super::{
    connect::{Pool, acquire},
    schema::account_binding as b,
};
use crate::{
    error::{Error, Result},
    identity::secrets::Keys,
};
use diesel::prelude::*;
use diesel_async::RunQueryDsl;
use uuid::Uuid;

/// The runtime only has INSERT and SELECT. An accidental secret rotation cannot silently
/// make every username look new or strand existing factors after the next restart.
pub async fn confirm(pool: &Pool, keys: &Keys) -> Result<()> {
    let expected = keys.digest("account key check", Uuid::nil(), b"sillok");
    let mut cx = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match diesel::insert_into(b::table)
        .values(b::account_binding_digest.eq(&expected[..]))
        .on_conflict_do_nothing()
        .execute(&mut cx)
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let registered = match b::table
        .find(true)
        .select(b::account_binding_digest)
        .first::<Vec<u8>>(&mut cx)
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !constant_time_eq::constant_time_eq(&registered, &expected) {
        tracing::error!("Account key does not match this database");
        return Err(Error::Config);
    }
    Ok(())
}
