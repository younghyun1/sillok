//! Verify the restored corpus before changing its generation. The caller holds one database transaction.

use super::{
    append,
    frames::Source,
    model::{Access, Stream},
    schema::{account, device, member, operation as o, roster},
};
use crate::error::{Error, Result};
use diesel::prelude::*;
use diesel_async::{AsyncPgConnection as Pg, RunQueryDsl};
use futures_util::TryStreamExt;
use sillok_core::policy::Role;
use sillok_wire::{
    device::Identity,
    membership::{DEVICE_LIMIT, Signed},
    recovery::{Mark, Restoration},
};
use std::{collections::BTreeSet, sync::Arc};
use uuid::Uuid;

/// Check every ACL entry against the signed document and the independent devices table.
async fn roster(
    cx: &mut Pg,
    stream: &Stream,
    body: &Restoration,
) -> Result<(Signed, BTreeSet<Uuid>)> {
    let id = stream.stream_id;
    let bytes = match roster::table
        .find((id, stream.stream_epoch))
        .select(roster::roster_body)
        .first::<Vec<u8>>(cx)
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let doc = match serde_json::from_slice::<Signed>(&bytes) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let members = match member::table
        .inner_join(device::table.on(device::device_id.eq(member::member_device_id)))
        .inner_join(account::table.on(account::account_id.eq(member::member_account_id)))
        .filter(member::member_stream_id.eq(id))
        .select((
            Access::as_select(),
            device::device_identity,
            device::device_account_id,
            device::device_enabled,
            account::account_enabled,
        ))
        .limit(DEVICE_LIMIT as i64 + 1)
        .load::<(Access, Vec<u8>, Uuid, bool, bool)>(cx)
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if members.len() != doc.roster.members.len() || members.len() > DEVICE_LIMIT {
        return Err(Error::Conflict);
    }
    let mut accepted = BTreeSet::new();
    let mut signed = false;
    for (entry, bytes, account, enabled, active) in members {
        let identity = match serde_json::from_slice::<Identity>(&bytes) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let peer = match doc.roster.member(account, entry.member_device_id) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if identity != peer.identity
            || entry.member_account_id != account
            || Role::from(entry.member_role) != peer.role
            || entry.member_after != peer.after
            || entry.member_since != peer.since
        {
            return Err(Error::Conflict);
        }
        if identity.device == doc.roster.owner {
            match doc.verify(&identity) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            signed = true;
        }
        if entry.member_accepted && enabled && active {
            accepted.insert(identity.device);
        }
    }
    if !signed || !accepted.contains(&body.record.device) {
        return Err(Error::Forbidden);
    }
    match body.verify(&doc) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok((doc, accepted))
}

/// Hash actual rows in order. Validate every member's entry point without retaining the history.
async fn prefix(cx: &mut Pg, body: &Restoration) -> Result<Mark> {
    let record = &body.record;
    let mut rows = match o::table
        .filter(o::operation_stream_id.eq(record.challenge.scope.stream))
        .order(o::operation_position)
        .select((
            o::operation_position,
            o::operation_hash,
            o::operation_sealed,
        ))
        .load_stream::<(i64, Vec<u8>, Vec<u8>)>(cx)
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut mark = Mark::default();
    loop {
        let row = match rows.try_next().await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let Some((position, hash, bytes)) = row else {
            break;
        };
        if blake3::hash(&bytes).as_bytes().as_slice() != hash {
            return Err(Error::Conflict);
        }
        match mark.push(position, &hash) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        if record
            .start(position)
            .is_some_and(|expected| expected != mark)
        {
            return Err(Error::Conflict);
        }
    }
    if mark.position != record.challenge.restored {
        return Err(Error::Conflict);
    }
    Ok(mark)
}

/// Recover a lost suffix with the original authorizations and the normal quota accounting.
pub(super) async fn repair(
    cx: &mut Pg,
    stream: &Stream,
    body: &Restoration,
    mut source: Source,
) -> Result<()> {
    let (doc, accepted) = match roster(cx, stream, body).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let doc = Arc::new(doc);
    let mut mark = match prefix(cx, body).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    loop {
        let roster = Arc::clone(&doc);
        let worker = tokio::task::spawn_blocking(move || {
            let result = source.next(&roster);
            (source, result)
        });
        let group = match worker.await {
            Ok((next, Ok(Some(group)))) => {
                source = next;
                group
            }
            Ok((_, Ok(None))) => break,
            Ok((_, Err(error))) => return Err(error),
            Err(_) => return Err(Error::Unavailable),
        };
        if !accepted.contains(&group.signer) {
            return Err(Error::Forbidden);
        }
        let mut pending = Vec::with_capacity(group.entries.len());
        for entry in &group.entries {
            let Some(next) = mark.position.checked_add(1) else {
                return Err(Error::Limit);
            };
            match mark.push(next, &entry.hash) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            pending.push((next, entry));
        }
        match append::store(
            cx,
            stream,
            group.signer,
            &group.proof,
            &pending,
            mark.position,
        )
        .await
        {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    if mark != body.record.end {
        return Err(Error::Conflict);
    }
    Ok(())
}
