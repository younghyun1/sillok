//! Offline recovery uses a separate credential under the same exclusive lease as the HTTP service.

use super::{
    connect::Database,
    model::Stream,
    schema::{
        ack, audit, backup_code, challenge, endpoint, enrollment, login, maintenance as m,
        recovery as r, stream as s,
    },
    scope,
};
use crate::error::{Error, Result};
use diesel::{
    dsl::{exists, now},
    prelude::*,
};
use diesel_async::{AsyncConnection, AsyncPgConnection as Pg, RunQueryDsl};
use sillok_wire::recovery::Challenge;
use uuid::Uuid;

/// The service and migration credentials cannot initiate recovery.
pub struct Offline(Pg);

impl Offline {
    /// Hold the single publisher lease until the command exits, including on rollback.
    pub async fn open(db: &Database) -> Result<Self> {
        let mut cx = match db.exclusive(true).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match scope::privileged(&mut cx).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(Self(cx))
    }

    /// Revoke all restored sign-in material and block publication until each owner confirms a common prefix.
    pub async fn fence(&mut self) -> Result<usize> {
        self.0
            .transaction(async |cx| {
                let pending = match m::table
                    .find(true)
                    .select(m::maintenance_pending)
                    .for_update()
                    .first::<bool>(cx)
                    .await
                {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                if pending {
                    return Err(Error::Conflict);
                }
                match diesel::update(login::table.filter(login::login_revoked.is_null()))
                    .set(login::login_revoked.eq(now))
                    .execute(cx)
                    .await
                {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                match diesel::delete(
                    enrollment::table.filter(enrollment::enrollment_used.is_null()),
                )
                .execute(cx)
                .await
                {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                match diesel::delete(challenge::table).execute(cx).await {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                // A code spent after the backup must never become usable a second time.
                match diesel::delete(backup_code::table).execute(cx).await {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                match diesel::delete(endpoint::table).execute(cx).await {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                match diesel::delete(ack::table).execute(cx).await {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                match diesel::delete(r::table).execute(cx).await {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                let count = match diesel::insert_into(r::table)
                    .values(s::table.select((
                        s::stream_id,
                        s::stream_generation,
                        s::stream_position,
                    )))
                    .into_columns((
                        r::recovery_stream_id,
                        r::recovery_previous_id,
                        r::recovery_restored,
                    ))
                    .execute(cx)
                    .await
                {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                match diesel::update(m::table.find(true))
                    .set(m::maintenance_pending.eq(count > 0))
                    .execute(cx)
                    .await
                {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                match diesel::insert_into(audit::table)
                    .values(audit::audit_kind.eq("restore"))
                    .execute(cx)
                    .await
                {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                Ok(count)
            })
            .await
    }

    /// Return one page of pending stream identifiers. Successful repairs leave this queue.
    pub async fn pending(&mut self) -> Result<Vec<Uuid>> {
        let ids = match r::table
            .filter(r::recovery_body.is_null())
            .select(r::recovery_stream_id)
            .order(r::recovery_stream_id)
            .limit(256)
            .load(&mut self.0)
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(ids)
    }

    /// Export a challenge which identifies the old and replacement generations without any keys.
    pub async fn challenge(&mut self, id: Uuid) -> Result<Challenge> {
        let (_, request) = match locked(&mut self.0, id).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(request)
    }

    /// Import a single owner repair. A failed operation leaves the previous generation untouched.
    pub async fn apply(&mut self, path: std::path::PathBuf) -> Result<i64> {
        let (body, source) =
            match tokio::task::spawn_blocking(move || super::frames::Source::open(path)).await {
                Ok(Ok(value)) => value,
                Ok(Err(error)) => return Err(error),
                Err(_) => return Err(Error::Unavailable),
            };
        self.0
            .transaction(async move |cx| {
                let record = &body.record;
                let id = record.challenge.scope.stream;
                let (stream, request) = match locked(cx, id).await {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                if request != record.challenge {
                    return Err(Error::Stale);
                }
                match super::restore::repair(cx, &stream, &body, source).await {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                let bytes = match serde_json::to_vec(&body) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                match diesel::update(s::table.find(id))
                    .set((
                        s::stream_generation.eq(request.generation),
                        s::stream_updated.eq(now),
                    ))
                    .execute(cx)
                    .await
                {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                match diesel::update(r::table.find(id))
                    .set(r::recovery_body.eq(&bytes))
                    .execute(cx)
                    .await
                {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                match diesel::insert_into(audit::table)
                    .values((
                        audit::audit_actor_id.eq(record.account),
                        audit::audit_device_id.eq(record.device),
                        audit::audit_stream_id.eq(id),
                        audit::audit_kind.eq("restore"),
                    ))
                    .execute(cx)
                    .await
                {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                let left = exists(r::table.filter(r::recovery_body.is_null()));
                match diesel::update(m::table.find(true))
                    .set(m::maintenance_pending.eq(left))
                    .execute(cx)
                    .await
                {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                Ok(record.end.position)
            })
            .await
    }
}

/// Both stored coordinates must still match the original backup.
async fn locked(cx: &mut Pg, id: Uuid) -> Result<(Stream, Challenge)> {
    let (stream, previous, generation, restored) = match s::table
        .inner_join(r::table.on(r::recovery_stream_id.eq(s::stream_id)))
        .filter(s::stream_id.eq(id))
        .filter(r::recovery_body.is_null())
        .select((
            Stream::as_select(),
            r::recovery_previous_id,
            r::recovery_generation_id,
            r::recovery_restored,
        ))
        .for_update()
        .first::<(Stream, Uuid, Uuid, i64)>(cx)
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if previous != stream.stream_generation || restored != stream.stream_position {
        return Err(Error::Conflict);
    }
    let pin = match stream.stream_pin.as_slice().try_into() {
        Ok(value) => value,
        Err(_) => return Err(Error::Conflict),
    };
    let request = Challenge {
        scope: stream.scope(),
        previous,
        generation,
        restored,
        pin,
    };
    Ok((stream, request))
}
