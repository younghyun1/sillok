//! Check the roster chain and the materialized device authorization rows.
//! The first locally available checkpoint can be a current-state admission.
use super::{archive, integrity::invalid, profile::Vault, root_key};
use crate::error::SillokError as Error;
use rusqlite::Connection;
use sillok_core::policy::{Role, Scope};
use sillok_wire::{device::Identity, membership::Signed};
use uuid::Uuid;

/// Keep a single prior roster. Scope and position must advance together.
pub(super) fn verify(conn: &Connection, vault: &Vault) -> Result<(), Error> {
    let mut scan=match conn.prepare("SELECT archive_id,archive_stream_id,archive_epoch,archive_checkpoint,
        membership_epoch,membership_position,membership_pin,membership_roster,
        withdrawn_archive_id IS NOT NULL FROM archive LEFT JOIN membership ON membership_archive_id=archive_id
        LEFT JOIN withdrawn ON withdrawn_archive_id=archive_id ORDER BY archive_id,membership_epoch") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut members=match conn.prepare("SELECT signer_account_id,signer_device_id,signer_public,member_role,member_eligible_ms
        FROM signer JOIN member ON member_archive_id=signer_archive_id AND member_epoch=signer_epoch AND member_account_id=signer_account_id
        WHERE signer_archive_id=?1 AND signer_epoch=?2") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match scan.query([]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut previous: Option<Signed> = None;
    let mut complete = true;
    loop {
        let next = match rows.next() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let Some(row) = next else { break };
        let (archive, stream, epoch, checkpoint, version, position, pin, raw, removed) =
            match <(
                Uuid,
                Uuid,
                i64,
                [u8; 32],
                Option<i64>,
                Option<i64>,
                Option<[u8; 32]>,
                Option<Vec<u8>>,
                bool,
            )>::try_from(row)
            {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
        let current = Scope {
            archive,
            stream,
            epoch,
        };
        if previous
            .as_ref()
            .is_some_and(|doc| doc.roster.scope.archive != archive)
        {
            if !complete {
                return Err(invalid());
            }
            previous = None;
        }
        let Some(raw) = raw else {
            let expected =
                match root_key::checkpoint(current, vault.account, &vault.device.identity()) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
            if epoch != 1 || checkpoint != *expected.as_bytes() {
                return Err(invalid());
            }
            continue;
        };
        let doc = match serde_json::from_slice::<Signed>(&raw) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let roster = &doc.roster;
        let scope = roster.scope;
        let digest = match doc.pin() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if Some(scope.epoch) != version
            || Some(roster.position) != position
            || Some(digest) != pin
            || scope.stream != stream
            || scope.archive != archive
            || scope.epoch > epoch
        {
            return Err(invalid());
        }
        complete = scope.epoch == epoch;
        if complete && digest != checkpoint {
            return Err(invalid());
        }
        match chain(&doc, previous.as_ref()) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let mut seen = 0;
        let mut signers = match members.query(rusqlite::params![archive, scope.epoch]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        loop {
            let next = match signers.next() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let Some(entry) = next else { break };
            let (actor, device, key, role, eligible) =
                match <(Uuid, Uuid, Vec<u8>, String, i64)>::try_from(entry) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
            let identity = match serde_json::from_slice::<Identity>(&key) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let member = match roster.member(actor, device) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if member.identity != identity
                || member.eligible_ms != eligible
                || archive::role_name(member.role) != role
                || removed && complete && actor == vault.account
            {
                return Err(invalid());
            }
            seen += 1;
        }
        let total = roster
            .members
            .iter()
            .filter(|m| !(removed && complete && m.account == vault.account))
            .count();
        if seen != total {
            return Err(invalid());
        }
        previous = Some(doc);
    }
    if !complete {
        return Err(invalid());
    }
    Ok(())
}

/// Later rotations are always signed by an account that owned the previous epoch.
fn chain(doc: &Signed, previous: Option<&Signed>) -> Result<(), Error> {
    let trusted = match previous {
        Some(parent) => parent,
        None => doc,
    };
    let owner = trusted
        .roster
        .members
        .iter()
        .find(|m| m.identity.device == doc.roster.owner && m.role == Role::Owner);
    let Some(owner) = owner else {
        return Err(invalid());
    };
    let result = match previous {
        Some(parent) => doc.successor(parent, owner.account, doc.roster.position),
        None if doc.roster.parent.is_none() => doc.genesis(owner.account, &owner.identity),
        None => doc.verify(&owner.identity),
    };
    match result {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
