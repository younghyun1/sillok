//! One consent record per device, bound to a single active login.
//! Dispatch is post-commit and best effort. It cannot delay an archive write.

use super::{
    connect::{Pool, acquire},
    model::Principal,
    schema::{account as a, device as d, endpoint as e, login as l, member as m},
};
use crate::error::{Error, Result};
use diesel::{
    dsl::{case_when, now},
    prelude::*,
};
use diesel_async::{AsyncConnection, RunQueryDsl};
use jiff::{SignedDuration, Timestamp};
use sillok_wire::{
    box_key::Key,
    push::{Registration, Service},
};
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Selectable, Queryable)]
#[diesel(table_name=e,check_for_backend(diesel::pg::Pg))]
pub struct Target {
    pub endpoint_device_id: Uuid,
    pub endpoint_login_id: Uuid,
    pub endpoint_box: Vec<u8>,
}

/// Encrypt provider capability tokens independently of archive keys.
pub async fn register(
    pool: &Pool,
    actor: Principal,
    key: Option<&Key>,
    registration: Option<Registration>,
) -> Result<()> {
    let record = match registration {
        Some(value) => {
            let Some(key) = key else {
                return Err(Error::Unavailable);
            };
            let bytes = match serde_json::to_vec(&value) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let bytes = Zeroizing::new(bytes);
            let sealed = match key.seal(&context(actor.device, actor.login), &bytes) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            drop(bytes);
            let raw = match serde_json::to_vec(&sealed) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            Some((raw, value.service == Service::Apns))
        }
        None => None,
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
        if let Some((raw, slow)) = record {
            let values = (
                e::endpoint_login_id.eq(actor.login),
                e::endpoint_box.eq(&raw),
                e::endpoint_updated.eq(now),
                e::endpoint_slow.eq(slow),
            );
            match diesel::insert_into(e::table)
                .values((e::endpoint_device_id.eq(actor.device), values))
                .on_conflict(e::endpoint_device_id)
                .do_update()
                .set(values)
                .execute(cx)
                .await
            {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        } else {
            match diesel::delete(e::table.find(actor.device))
                .execute(cx)
                .await
            {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    })
    .await
}

/// Claim one bounded batch. Membership, consent, login and pacing are checked in the database.
pub async fn claim(pool: &Pool, actor: Principal, stream: Uuid) -> Result<Vec<Target>> {
    let at = Timestamp::now();
    let slow = match at.checked_add(SignedDuration::from_mins(21)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let fast = match at.checked_add(SignedDuration::from_secs(30)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut conn = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    conn.transaction(async |cx| {
        match actor.notify(cx, stream).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let eligible = m::table
            .inner_join(d::table.on(d::device_id.eq(m::member_device_id)))
            .inner_join(a::table.on(a::account_id.eq(d::device_account_id)))
            .inner_join(l::table.on(l::login_device_id.eq(d::device_id)))
            .filter(m::member_stream_id.eq(stream))
            .filter(m::member_accepted)
            .filter(d::device_enabled)
            .filter(d::device_id.ne(actor.device))
            .filter(a::account_enabled)
            .filter(l::login_revoked.is_null())
            .filter(l::login_end.gt(now))
            .select(l::login_id);
        let next =
            case_when::<_, _, diesel::sql_types::Timestamptz>(e::endpoint_slow.eq(true), slow)
                .otherwise(fast);
        let targets = match diesel::update(
            e::table
                .filter(e::endpoint_login_id.eq_any(eligible))
                .filter(e::endpoint_next.le(now)),
        )
        .set(e::endpoint_next.eq(next))
        .returning(Target::as_returning())
        .get_results(cx)
        .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(targets)
    })
    .await
}

impl crate::repository::push::Destination for Target {
    /// Neither another login nor another device can reuse this encrypted destination.
    fn open(&self, key: &Key) -> Result<Registration> {
        let sealed = match serde_json::from_slice(&self.endpoint_box) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let bytes = match key.open(
            &context(self.endpoint_device_id, self.endpoint_login_id),
            &sealed,
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let record = match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(record)
    }
}

/// Fixed-width associated data for the dedicated push service key.
fn context(device: Uuid, login: Uuid) -> [u8; 32] {
    let mut out = [0; 32];
    out[..16].copy_from_slice(device.as_bytes());
    out[16..].copy_from_slice(login.as_bytes());
    out
}

impl crate::repository::push::Endpoints for super::postgres::Postgres {
    type Target = Target;
    async fn register(
        &self,
        actor: Principal,
        key: Option<&Key>,
        value: Option<Registration>,
    ) -> Result<()> {
        register(&self.0, actor, key, value).await
    }
    async fn claim(&self, actor: Principal, stream: Uuid) -> Result<Vec<Target>> {
        claim(&self.0, actor, stream).await
    }
}
