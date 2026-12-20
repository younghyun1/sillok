//! Five-minute, single-use PKCE challenges shared by all relay instances.

use super::{
    connect::{Pool, acquire},
    schema::challenge as c,
};
use crate::error::{Error, Result};
use diesel::{dsl::now, prelude::*};
use diesel_async::RunQueryDsl;
use jiff::{SignedDuration, Timestamp};
use sillok_wire::authorization::{Start, Target, valid};

/// Persist only the state hash and public S256 code challenge.
pub async fn begin(pool: &Pool, start: &Start) -> Result<()> {
    match start.validate() {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let hash = blake3::hash(start.state.as_bytes());
    let method = match start.target {
        Target::Desktop => "desktop",
        Target::Web => "web",
        Target::Mobile => "mobile",
    };
    let expires = match Timestamp::now().checked_add(SignedDuration::from_mins(5)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut cx = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match diesel::insert_into(c::table)
        .values((
            c::challenge_state.eq(hash.as_bytes().as_slice()),
            c::challenge_pkce.eq(&start.challenge),
            c::challenge_method.eq(method),
            c::challenge_port.eq(i32::from(start.port)),
            c::challenge_expires.eq(expires),
            c::challenge_enrollment.eq(start.enrollment.as_ref().map(|digest| digest.as_slice())),
        ))
        .execute(&mut cx)
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Routing and redemption use the same bound redirect. Nothing from the URI sets the target.
pub async fn lookup(pool: &Pool, state: &str, consume: bool) -> Result<Start> {
    if !valid(state) {
        return Err(Error::Unauthorized);
    }
    let hash = blake3::hash(state.as_bytes());
    let mut cx = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let filter = c::table
        .filter(c::challenge_state.eq(hash.as_bytes().as_slice()))
        .filter(c::challenge_expires.gt(now));
    let columns = (
        c::challenge_method,
        c::challenge_port,
        c::challenge_pkce,
        c::challenge_enrollment,
    );
    type Row = (String, i32, String, Option<Vec<u8>>);
    let row = if consume {
        diesel::delete(filter)
            .returning(columns)
            .get_result::<Row>(&mut cx)
            .await
            .optional()
    } else {
        filter
            .select(columns)
            .first::<Row>(&mut cx)
            .await
            .optional()
    };
    let (method, port, challenge, digest) = match row {
        Ok(Some(value)) => value,
        Ok(None) => return Err(Error::Unauthorized),
        Err(error) => return Err(error.into()),
    };
    let target = match method.as_str() {
        "web" => Target::Web,
        "desktop" => Target::Desktop,
        "mobile" => Target::Mobile,
        _ => return Err(Error::Invalid),
    };
    let port = match u16::try_from(port) {
        Ok(value) => value,
        Err(_) => return Err(Error::Invalid),
    };
    let enrollment = match digest {
        Some(value) => match value.try_into() {
            Ok(digest) => Some(digest),
            Err(_) => return Err(Error::Invalid),
        },
        None => None,
    };
    Ok(Start {
        enrollment,
        target,
        port,
        challenge,
        state: state.into(),
    })
}

/// Purge expired public flows and old credential hashes in bounded chunks.
pub async fn prune(pool: &Pool) -> Result<()> {
    use super::schema::{enrollment, login};
    let mut cx = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let expired = match c::table
        .filter(c::challenge_expires.lt(now))
        .select(c::challenge_id)
        .limit(1024)
        .load::<uuid::Uuid>(&mut cx)
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match diesel::delete(c::table.filter(c::challenge_id.eq_any(expired)))
        .execute(&mut cx)
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let old = match login::table
        .filter(login::login_end.lt(now))
        .select(login::login_id)
        .limit(256)
        .load::<uuid::Uuid>(&mut cx)
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match diesel::delete(login::table.filter(login::login_id.eq_any(old)))
        .execute(&mut cx)
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let spent = match enrollment::table
        .filter(enrollment::enrollment_expires.lt(now))
        .filter(enrollment::enrollment_admin.eq(false))
        .select(enrollment::enrollment_id)
        .limit(256)
        .load::<uuid::Uuid>(&mut cx)
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match diesel::delete(enrollment::table.filter(enrollment::enrollment_id.eq_any(spent)))
        .execute(&mut cx)
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
