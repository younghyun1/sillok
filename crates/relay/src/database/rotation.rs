//! Bulk-install a verified roster, scoped grants and optional sanitized baseline.

use super::{
    model::Membership,
    schema::{member as m, parcel as p, roster as r},
};
use crate::error::{Error, Result};
use diesel::{prelude::*, upsert::excluded};
use diesel_async::{AsyncPgConnection as Pg, RunQueryDsl};
use jiff::Timestamp;
use sillok_wire::{
    baseline::Snapshot,
    grant::Grant,
    membership::{SNAPSHOT_LIMIT, Signed},
};
use uuid::Uuid;

/// Only opaque packets are persisted by the relay.
#[derive(Insertable)]
#[diesel(table_name=p)]
struct Packet {
    parcel_stream_id: Uuid,
    parcel_epoch: i64,
    parcel_device_id: Uuid,
    parcel_invitation_id: Uuid,
    parcel_expires: Timestamp,
    parcel_body: Vec<u8>,
}

/// Prepared outside the database transaction so expensive encoding does not hold a lock.
pub(super) struct Prepared {
    pub doc: Signed,
    pub pin: [u8; 32],
    pub size: i64,
    bytes: Vec<u8>,
    snapshot: Option<Vec<u8>>,
    packets: Vec<Packet>,
}

impl Prepared {
    /// Enforce independent roster, grant and snapshot budgets.
    pub fn new(doc: Signed, grants: &[Grant], baseline: Option<&Snapshot>) -> Result<Self> {
        let pin = match doc.pin() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let bytes = match serde_json::to_vec(&doc) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let snapshot = match baseline.map(serde_json::to_vec).transpose() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if bytes.len() > 1 << 20 || snapshot.as_ref().is_some_and(|v| v.len() > SNAPSHOT_LIMIT) {
            return Err(Error::Limit);
        }
        let mut packets = Vec::with_capacity(grants.len());
        let mut size = bytes.len()
            + match &snapshot {
                Some(body) => body.len(),
                None => 0,
            };
        for grant in grants {
            let inv = &grant.invitation;
            let body = match serde_json::to_vec(grant) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if body.len() > 65536 {
                return Err(Error::Limit);
            }
            size += body.len();
            packets.push(Packet {
                parcel_stream_id: inv.next.stream,
                parcel_epoch: inv.next.epoch,
                parcel_device_id: inv.device,
                parcel_invitation_id: inv.id,
                parcel_expires: inv.expires,
                parcel_body: body,
            });
        }
        Ok(Self {
            doc,
            pin,
            size: size as i64,
            bytes,
            snapshot,
            packets,
        })
    }
}

/// Deleting only missing devices preserves existing acknowledgements and acceptance.
pub(super) async fn install(cx: &mut Pg, change: &Prepared, owner: Uuid, same: bool) -> Result<()> {
    let doc = &change.doc.roster;
    let id = doc.scope.stream;
    let keep: Vec<_> = doc
        .members
        .iter()
        .map(|entry| entry.identity.device)
        .collect();
    if same {
        // Pending invitations are signed for a fixed role. Require acceptance or explicit removal first.
        let pending = match m::table
            .filter(m::member_stream_id.eq(id))
            .filter(m::member_accepted.eq(false))
            .filter(m::member_device_id.eq_any(&keep))
            .select((m::member_device_id, m::member_role))
            .limit(sillok_wire::membership::DEVICE_LIMIT as i64)
            .load::<(Uuid, Membership)>(cx)
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        for (device, role) in pending {
            if !doc
                .members
                .iter()
                .any(|m| m.identity.device == device && Membership::from(m.role) == role)
            {
                return Err(Error::Conflict);
            }
        }
        // Delete stale key packets even when the same device may receive a new invitation later.
        match diesel::delete(
            p::table
                .filter(p::parcel_stream_id.eq(id))
                .filter(p::parcel_device_id.ne_all(&keep)),
        )
        .execute(cx)
        .await
        {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match diesel::delete(
            m::table
                .filter(m::member_stream_id.eq(id))
                .filter(m::member_device_id.ne_all(&keep)),
        )
        .execute(cx)
        .await
        {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    let members = doc
        .members
        .iter()
        .map(|entry| {
            (
                m::member_account_id.eq(entry.account),
                m::member_stream_id.eq(id),
                m::member_device_id.eq(entry.identity.device),
                m::member_role.eq(Membership::from(entry.role)),
                m::member_after.eq(entry.after),
                m::member_joined.eq(doc.scope.epoch),
                m::member_since.eq(entry.since),
                m::member_accepted.eq(owner == entry.identity.device),
            )
        })
        .collect::<Vec<_>>();
    match diesel::insert_into(m::table)
        .values(&members)
        .on_conflict((m::member_stream_id, m::member_device_id))
        .do_update()
        .set(m::member_role.eq(excluded(m::member_role)))
        .execute(cx)
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match diesel::insert_into(r::table)
        .values((
            r::roster_stream_id.eq(id),
            r::roster_epoch.eq(doc.scope.epoch),
            r::roster_owner_id.eq(doc.owner),
            r::roster_body.eq(&change.bytes),
            r::roster_snapshot.eq(change.snapshot.as_deref()),
        ))
        .execute(cx)
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    use super::schema::stream as s;
    let roles = match m::table
        .filter(m::member_stream_id.eq(id))
        .filter(m::member_accepted)
        .select(m::member_role)
        .limit(sillok_wire::membership::DEVICE_LIMIT as i64)
        .load::<Membership>(cx)
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    // A pending invitation cannot inherit sole control. Abort the complete stream transition.
    if !roles.contains(&Membership::Owner) {
        return Err(Error::Forbidden);
    }
    match diesel::update(s::table.find(id))
        .set(s::stream_members.eq(roles.len() as i32))
        .execute(cx)
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    if !change.packets.is_empty() {
        match diesel::insert_into(p::table)
            .values(&change.packets)
            .execute(cx)
            .await
        {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}
