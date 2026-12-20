//! Snapshot reads with an explicit high-water mark and a pre-allocation size plan.

use super::{
    connect::{Pool, acquire},
    model::{Principal, Stream},
    schema::{bundle as b, operation as o, stream as s},
};
use crate::error::{Error, Result};
use diesel::prelude::*;
use diesel_async::{AsyncPgConnection as Pg, RunQueryDsl};
use sillok_wire::{
    OBJECT_LIMIT, PAGE_COUNT, PAGE_LIMIT,
    protocol::Cursor,
    transfer::{Delivered, Delivery, Range},
};
use std::collections::BTreeMap;
use uuid::Uuid;

/// Sizes are known before PostgreSQL sends the potentially large ciphertext and proof values.
struct Plan {
    bundles: BTreeMap<Uuid, u16>,
    last: i64,
}

impl Plan {
    /// Leave space for the JSON framing and never deduct duplicate signatures twice.
    fn fit(after: i64, rows: Vec<(i64, Uuid, i32, i32)>) -> Result<Self> {
        let mut plan = Self {
            bundles: BTreeMap::new(),
            last: after,
        };
        let mut total = 256usize;
        for (position, bundle, size, proof) in rows {
            if size <= 0 || proof <= 0 || plan.last.checked_add(1) != Some(position) {
                return Err(Error::Conflict);
            }
            let existing = plan.bundles.contains_key(&bundle);
            total = total
                .saturating_add(size as usize + 90 + if existing { 0 } else { proof as usize + 1 });
            if total > PAGE_LIMIT && plan.last != after {
                break;
            }
            if total > OBJECT_LIMIT {
                return Err(Error::Limit);
            }
            if !existing {
                plan.bundles.insert(bundle, plan.bundles.len() as u16);
            }
            plan.last = position;
        }
        Ok(plan)
    }
}

type Data = (i64, Vec<(Uuid, Vec<u8>)>, Vec<(i64, Uuid, Vec<u8>)>);

/// Use two bounded bulk reads to avoid multiplying a large post-quantum signature by every event.
async fn load(cx: &mut Pg, id: Uuid, after: i64, head: i64) -> Result<Data> {
    let sizes = match o::table
        .inner_join(b::table.on(b::bundle_id.eq(o::operation_bundle_id)))
        .filter(o::operation_stream_id.eq(id))
        .filter(o::operation_position.gt(after))
        .filter(o::operation_position.le(head))
        .select((
            o::operation_position,
            b::bundle_id,
            o::operation_size,
            b::bundle_size,
        ))
        .order(o::operation_position)
        .limit(PAGE_COUNT as i64)
        .load::<(i64, Uuid, i32, i32)>(cx)
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let plan = match Plan::fit(after, sizes) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if plan.last == after {
        return if head == after {
            Ok((head, Vec::new(), Vec::new()))
        } else {
            Err(Error::Conflict)
        };
    }
    let proofs = match b::table
        .filter(b::bundle_stream_id.eq(id))
        .filter(b::bundle_id.eq_any(plan.bundles.keys().copied()))
        .select((b::bundle_id, b::bundle_proof))
        .load(cx)
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let objects = match o::table
        .filter(o::operation_stream_id.eq(id))
        .filter(o::operation_position.gt(after))
        .filter(o::operation_position.le(plan.last))
        .select((
            o::operation_position,
            o::operation_bundle_id,
            o::operation_sealed,
        ))
        .order(o::operation_position)
        .load(cx)
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok((head, proofs, objects))
}

/// Embed each proof once, ordered by its first reference.
fn decode(after: Cursor, (head, signatures, rows): Data) -> Result<Delivery> {
    let mut entries = Vec::with_capacity(rows.len());
    let mut proofs = Vec::with_capacity(signatures.len());
    let mut index = BTreeMap::new();
    for (id, bytes) in signatures {
        let value = match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        index.insert(id, proofs.len() as u16);
        proofs.push(value);
    }
    for (position, id, raw) in rows {
        let proof = match index.get(&id) {
            Some(i) => *i,
            None => return Err(Error::Conflict),
        };
        let object = match serde_json::from_slice(&raw) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        entries.push(Delivered {
            position,
            proof,
            object,
        });
    }
    Ok(Delivery {
        after,
        head,
        entries,
        proofs,
    })
}

/// Removals and object changes cannot mix within a returned page.
pub async fn page(pool: &Pool, actor: Principal, id: Uuid, range: Range) -> Result<Delivery> {
    let mut conn = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let result: Result<Data> = conn
        .build_transaction()
        .repeatable_read()
        .read_only()
        .run(async |cx| {
            match actor.bind(cx).await {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            let member = match actor.access(cx, id).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if !member.member_accepted || range.after < member.member_after {
                return Err(Error::Forbidden);
            }
            let stream = match s::table
                .find(id)
                .select(Stream::as_select())
                .first(cx)
                .await
            {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let head = match range.through {
                Some(value) => value,
                None => stream.stream_position,
            };
            if range.generation != stream.stream_generation
                || range.after > head
                || head > stream.stream_position
            {
                return Err(Error::Stale);
            }
            load(cx, id, range.after, head).await
        })
        .await;
    drop(conn);
    let values = match result {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let after = Cursor {
        generation: range.generation,
        position: range.after,
    };
    match tokio::task::spawn_blocking(move || decode(after, values)).await {
        Ok(value) => value,
        Err(_) => Err(Error::Unavailable),
    }
}
