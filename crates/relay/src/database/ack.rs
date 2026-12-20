//! Acknowledgements represent applied durable state, never delivery of an OS banner.

use super::{
    connect::{Pool, acquire},
    model::Principal,
    schema::ack as a,
};
use crate::error::{Error, Result};
use diesel::{dsl::now, prelude::*, upsert::excluded};
use diesel_async::{AsyncConnection, RunQueryDsl};
use sillok_wire::{directory::ReceiptState, protocol::Cursor};
use uuid::Uuid;

/// Per-device positions are monotone within one server generation. Counts reveal no member identity.
pub async fn acknowledge(
    pool: &Pool,
    actor: Principal,
    id: Uuid,
    cursor: Cursor,
) -> Result<(ReceiptState, bool)> {
    let mut conn = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    conn.transaction(async |cx| {
        let (stream, member) = match actor.lock(cx, id).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if cursor.generation != stream.stream_generation
            || cursor.position < member.member_after
            || cursor.position > stream.stream_position
        {
            return Err(Error::Stale);
        }
        let upsert = diesel::insert_into(a::table)
            .values((
                a::ack_stream_id.eq(id),
                a::ack_device_id.eq(actor.device),
                a::ack_position.eq(cursor.position),
            ))
            .on_conflict((a::ack_stream_id, a::ack_device_id))
            .do_update()
            .set((
                a::ack_position.eq(excluded(a::ack_position)),
                a::ack_updated.eq(now),
            ));
        let advanced = match diesel::query_dsl::methods::FilterDsl::filter(
            upsert,
            a::ack_position.lt(cursor.position),
        )
        .execute(cx)
        .await
        {
            Ok(count) => count > 0,
            Err(error) => return Err(error.into()),
        };
        let devices = i64::from(stream.stream_members);
        let applied: i64 = match a::table
            .filter(a::ack_stream_id.eq(id))
            .filter(a::ack_position.ge(cursor.position))
            .count()
            .get_result(cx)
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok((
            ReceiptState {
                position: cursor.position,
                devices,
                applied,
            },
            advanced,
        ))
    })
    .await
}
