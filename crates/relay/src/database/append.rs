//! Idempotent per-stream bulk commit. Signatures and serialization happen before the head lock.

use super::{
    connect::{Pool, acquire},
    devices,
    membership::charge,
    model::{Principal, Stream},
    schema::{bundle as b, operation as o, retirement, stream as s},
};
use crate::error::{Error, Result};
use diesel::{dsl::now, prelude::*};
use diesel_async::{AsyncConnection, AsyncPgConnection as Pg, RunQueryDsl};
use sillok_core::policy::{Class, Role, Scope};
use sillok_wire::{
    directory::Address,
    protocol::{Cursor, Receipt},
    transfer::{Accepted, Upload},
};
use std::collections::BTreeMap;
use uuid::Uuid;

pub(super) struct Sealed {
    pub(super) id: Uuid,
    pub(super) class: Class,
    pub(super) data: Vec<u8>,
    pub(super) hash: [u8; 32],
}

struct Prepared {
    signer: Uuid,
    scope: Scope,
    generation: Uuid,
    entries: Vec<Sealed>,
    proof: Vec<u8>,
}

/// Verify group and single-event signatures on a bounded worker. The actual role is fenced at commit.
async fn prepare(
    pool: &Pool,
    actor: Principal,
    upload: Upload,
    size: usize,
    large: bool,
) -> Result<Prepared> {
    let writer = match devices::resolve(
        pool,
        Address {
            account: actor.account,
            device: upload.checkpoint.signer,
        },
    )
    .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let worker = tokio::task::spawn_blocking(move || {
        let scope = upload.checkpoint.scope;
        let records =
            match upload.verified_records(&writer.identity, scope, Role::Editor, size, large) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
        let proof = match serde_json::to_vec(&upload.checkpoint) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if proof.len() > 65536 {
            return Err(Error::Limit);
        }
        // Recovery and older clients use canonical JSON. A compact request
        // must still fit the legacy proof and object budgets when expanded.
        let total = proof.len() + records.iter().map(Vec::len).sum::<usize>();
        match super::payload::check_group(records.len(), total) {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        let mut entries = Vec::with_capacity(records.len());
        for (object, data) in upload.batch.changes.into_iter().zip(records) {
            let hash = *blake3::hash(&data).as_bytes();
            entries.push(Sealed {
                id: object.header.operation,
                class: object.header.class,
                data,
                hash,
            });
        }
        Ok(Prepared {
            signer: upload.checkpoint.signer,
            scope,
            generation: upload.batch.generation,
            entries,
            proof,
        })
    });
    match worker.await {
        Ok(value) => value,
        Err(_) => Err(Error::Unavailable),
    }
}

/// A collision records only the offender and scope. No incoming bytes enter the stream.
pub async fn append(
    pool: &Pool,
    actor: Principal,
    id: Uuid,
    upload: Upload,
    size: usize,
    large: bool,
) -> Result<(Accepted, bool)> {
    let batch = match prepare(pool, actor, upload, size, large).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if batch.scope.stream != id {
        return Err(Error::Invalid);
    }
    let mut conn = match acquire(pool).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let result: Result<Option<(Accepted, bool)>> = conn
        .transaction(async |cx| {
            let (stream, member) = match actor.lock(cx, id).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if stream.stream_generation != batch.generation || stream.scope() != batch.scope {
                return Err(Error::Stale);
            }
            let held = match diesel::select(diesel::dsl::exists(
                retirement::table.filter(retirement::retirement_stream_id.eq(id)),
            ))
            .get_result::<bool>(cx)
            .await
            {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if held {
                return Err(Error::Stale);
            }
            let role = Role::from(member.member_role);
            if batch.entries.iter().any(|v| !role.allows(v.class)) {
                return Err(Error::Forbidden);
            }
            if batch.signer != actor.device {
                if role != Role::Owner {
                    return Err(Error::Forbidden);
                }
                match actor.coauthor(cx, id, batch.signer).await {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
            }
            let ids: Vec<_> = batch.entries.iter().map(|entry| entry.id).collect();
            let rows = match o::table
                .filter(o::operation_stream_id.eq(id))
                .filter(o::operation_event_id.eq_any(ids))
                .select((
                    o::operation_event_id,
                    o::operation_position,
                    o::operation_hash,
                ))
                .load::<(Uuid, i64, Vec<u8>)>(cx)
                .await
            {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let existing: BTreeMap<_, _> = rows
                .into_iter()
                .map(|(id, pos, bytes)| (id, (pos, bytes)))
                .collect();
            let mut pending = Vec::with_capacity(batch.entries.len());
            let mut receipts = Vec::with_capacity(batch.entries.len());
            let mut position = stream.stream_position;
            for entry in &batch.entries {
                let assigned = match existing.get(&entry.id) {
                    Some((pos, digest)) if digest == &entry.hash => *pos,
                    Some(_) => {
                        match actor.record(cx, Some(id), "collision").await {
                            Ok(_) => {}
                            Err(error) => return Err(error),
                        }
                        return Ok(None);
                    }
                    None => {
                        position = match position.checked_add(1) {
                            Some(v) => v,
                            None => return Err(Error::Quota),
                        };
                        pending.push((position, entry));
                        position
                    }
                };
                receipts.push(Receipt {
                    operation: entry.id,
                    position: assigned,
                });
            }
            if !pending.is_empty() {
                match store(cx, &stream, actor.device, &batch.proof, &pending, position).await {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
            }
            Ok(Some((
                Accepted {
                    cursor: Cursor {
                        generation: stream.stream_generation,
                        position,
                    },
                    receipts,
                },
                !pending.is_empty(),
            )))
        })
        .await;
    match result {
        Ok(Some(value)) => Ok(value),
        Ok(None) => Err(Error::Conflict),
        Err(error) => Err(error),
    }
}

/// Store at most one signature bundle and one batch insert. A rollback releases all positions.
pub(super) async fn store(
    cx: &mut Pg,
    stream: &Stream,
    device: Uuid,
    proof: &[u8],
    entries: &[(i64, &Sealed)],
    position: i64,
) -> Result<()> {
    let id = stream.stream_id;
    let size = (proof.len() + entries.iter().map(|(_, v)| v.data.len()).sum::<usize>()) as i64;
    match charge(cx, stream.stream_creator_id, size).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let bundle: Uuid = match diesel::insert_into(b::table)
        .values((
            b::bundle_stream_id.eq(id),
            b::bundle_device_id.eq(device),
            b::bundle_epoch.eq(stream.stream_epoch),
            b::bundle_size.eq(proof.len() as i32),
            b::bundle_proof.eq(proof),
        ))
        .returning(b::bundle_id)
        .get_result(cx)
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let rows = entries
        .iter()
        .map(|(pos, entry)| {
            (
                o::operation_stream_id.eq(id),
                o::operation_position.eq(pos),
                o::operation_device_id.eq(device),
                o::operation_event_id.eq(entry.id),
                o::operation_bundle_id.eq(bundle),
                o::operation_hash.eq(&entry.hash[..]),
                o::operation_sealed.eq(&entry.data),
                o::operation_size.eq(entry.data.len() as i32),
            )
        })
        .collect::<Vec<_>>();
    match diesel::insert_into(o::table)
        .values(&rows)
        .execute(cx)
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match diesel::update(s::table.find(id))
        .set((
            s::stream_position.eq(position),
            s::stream_bytes.eq(s::stream_bytes + size),
            s::stream_updated.eq(now),
        ))
        .execute(cx)
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
