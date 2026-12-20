//! Snapshot reads with an explicit high-water mark and a pre-allocation size plan.

use super::{
    connect::{Pool, acquire},
    model::Principal,
    payload::{Data, decode, load},
    postgres::Postgres,
    schema::{member as m, stream as s},
};
use crate::{
    error::{Error, Result},
    repository::changes::{Page, PageKey, Pages, Probe, Read},
};
use bytes::Bytes;
use diesel::prelude::*;
use diesel_async::{AsyncPgConnection as Pg, RunQueryDsl};
use sillok_wire::{
    OBJECT_LIMIT, PAGE_LIMIT,
    protocol::Cursor,
    transfer::{Delivery, Range},
};
use uuid::Uuid;

/// Resolve both operation and proof cutoffs in the same snapshot as the stream head.
/// Row-level security still enforces these limits when the payload must be fetched.
async fn authorize(cx: &mut Pg, read: Read) -> Result<PageKey> {
    let Read {
        actor,
        range,
        stream,
    } = read;
    match actor.bind(cx).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let (archive, generation, epoch, position, since, floor) = match m::table
        .inner_join(s::table.on(s::stream_id.eq(m::member_stream_id)))
        .filter(m::member_device_id.eq(actor.device))
        .filter(m::member_account_id.eq(actor.account))
        .filter(m::member_stream_id.eq(stream))
        .filter(m::member_accepted)
        .select((
            s::stream_archive_id,
            s::stream_generation,
            s::stream_epoch,
            s::stream_position,
            m::member_since,
            m::member_after,
        ))
        .first::<(Uuid, Uuid, i64, i64, i64, i64)>(cx)
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if range.after < floor {
        return Err(Error::Forbidden);
    }
    let head = match range.through {
        Some(end) => end,
        None => position,
    };
    if range.generation != generation || range.after > head || head > position {
        return Err(Error::Stale);
    }
    Ok(PageKey {
        archive,
        stream,
        generation,
        epoch,
        since,
        floor,
        after: range.after,
        head,
    })
}

/// Complete the database transaction before any network cache operation or JSON work.
enum Resolve {
    Ready(Page),
    Rows(PageKey, Data),
}

async fn read_snapshot(
    pool: &Pool,
    read: Read,
    probe: impl FnOnce(PageKey) -> Probe + Send,
) -> Result<Resolve> {
    let mut conn = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    conn.build_transaction()
        .repeatable_read()
        .read_only()
        .run(async move |cx| {
            let key = match authorize(cx, read).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if key.after == key.head {
                return Ok(Resolve::Rows(key, (key.head, Vec::new(), Vec::new())));
            }
            match probe(key) {
                Probe::Hit(body) => Ok(Resolve::Ready(Page::Hit(body))),
                Probe::Remote => Ok(Resolve::Ready(Page::Remote(key))),
                Probe::Load => {
                    let rows = match load(cx, key.stream, key.after, key.head).await {
                        Ok(value) => value,
                        Err(error) => return Err(error),
                    };
                    Ok(Resolve::Rows(key, rows))
                }
            }
        })
        .await
}

impl PageKey {
    /// Cursor before the first item in this response.
    fn cursor(self) -> Cursor {
        Cursor {
            generation: self.generation,
            position: self.after,
        }
    }
}

/// Direct typed access for the offline recovery comparison.
pub async fn page(pool: &Pool, actor: Principal, id: Uuid, range: Range) -> Result<Delivery> {
    let read = Read {
        actor,
        stream: id,
        range,
    };
    let result = match read_snapshot(pool, read, |_| Probe::Load).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Resolve::Rows(key, data) = result else {
        return Err(Error::Conflict);
    };
    match tokio::task::spawn_blocking(move || decode(key.cursor(), data)).await {
        Ok(value) => value,
        Err(_) => Err(Error::Unavailable),
    }
}

/// Axum can return this buffer unchanged. Cache hits avoid JSON reconstruction on runtime threads.
fn encode(key: PageKey, data: Data) -> Result<Page> {
    let delivery = match decode(key.cursor(), data) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let bytes = match serde_json::to_vec(&delivery) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let cap = if delivery.entries.len() <= 1 {
        OBJECT_LIMIT
    } else {
        PAGE_LIMIT
    };
    if bytes.len() > cap {
        return Err(Error::Limit);
    }
    Ok(Page::Loaded(key, Bytes::from(bytes.into_boxed_slice())))
}

impl Pages for Postgres {
    async fn snapshot(
        &self,
        read: Read,
        probe: impl FnOnce(PageKey) -> Probe + Send,
    ) -> Result<Page> {
        let result = match read_snapshot(&self.0, read, probe).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match result {
            Resolve::Ready(page) => Ok(page),
            Resolve::Rows(key, data) if key.after == key.head => encode(key, data),
            Resolve::Rows(key, data) => {
                match tokio::task::spawn_blocking(move || encode(key, data)).await {
                    Ok(value) => value,
                    Err(_) => Err(Error::Unavailable),
                }
            }
        }
    }
}
