//! Archive enrollment and epoch-scoped authority. All mutations use the caller's transaction.

use crate::error::SillokError as Error;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sillok_core::{
    policy::{Role, Scope},
    task::valid,
};
use sillok_wire::{
    box_key::Key,
    device::{Device, Identity},
};
use uuid::Uuid;

/// Metadata the current account is authorized to see.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Archive {
    pub scope: Scope,
    pub name: String,
    pub kind: String,
    pub role: Role,
    pub partial: bool,
    pub generation: i64,
}

/// Archive names are not unique and never used for authorization.
pub fn create(
    conn: &Connection,
    id: Uuid,
    name: &str,
    kind: &str,
    account: Uuid,
    device: &Device,
) -> Result<Scope, Error> {
    if !valid(name, 96) || id.is_nil() || account.is_nil() {
        return Err(sillok_core::Error::Invalid("archive").into());
    }
    let scope = Scope {
        archive: id,
        stream: Uuid::now_v7(),
        epoch: 1,
    };
    let key = match Key::random() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let identity = device.identity();
    let checkpoint = match serde_json::to_vec(&("sillok-v2-genesis", scope, account, &identity)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let hash = blake3::hash(&checkpoint);
    match conn.execute("INSERT INTO archive(archive_id,archive_name,archive_kind,archive_stream_id,archive_epoch,archive_checkpoint) VALUES(?1,?2,?3,?4,1,?5)",params![id,name,kind,scope.stream,hash.as_bytes()]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match install_key(conn, scope, &key) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match add_member(
        conn,
        scope,
        account,
        Role::Owner,
        jiff::Timestamp::MIN.as_millisecond(),
        &identity,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(scope)
}

/// Write one independently generated or received epoch key to the encrypted database.
pub fn install_key(conn: &Connection, scope: Scope, key: &Key) -> Result<(), Error> {
    match conn.execute(
        "INSERT INTO archive_key VALUES(?1,?2,?3)",
        params![scope.archive, scope.epoch, key.expose()],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Called only after authenticated membership transitions.
pub fn add_member(
    conn: &Connection,
    scope: Scope,
    account: Uuid,
    role: Role,
    eligible_ms: i64,
    identity: &Identity,
) -> Result<(), Error> {
    let public = match serde_json::to_vec(identity) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let role = role_name(role);
    match conn.execute(
        "INSERT INTO member(member_archive_id,member_epoch,member_account_id,member_eligible_ms,member_role) VALUES(?1,?2,?3,?4,?5) ON CONFLICT DO NOTHING",
        params![scope.archive, scope.epoch, account,eligible_ms, role],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute(
        "INSERT INTO signer VALUES(?1,?2,?3,?4,?5)",
        params![scope.archive, scope.epoch, identity.device, account, public],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Stable SQLite labels.
pub fn role_name(role: Role) -> &'static str {
    match role {
        Role::Viewer => "viewer",
        Role::Participant => "participant",
        Role::Editor => "editor",
        Role::Owner => "owner",
    }
}

/// Decode without granting any unknown role.
pub fn parse_role(value: &str) -> Result<Role, Error> {
    match value {
        "viewer" => Ok(Role::Viewer),
        "participant" => Ok(Role::Participant),
        "editor" => Ok(Role::Editor),
        "owner" => Ok(Role::Owner),
        _ => Err(sillok_core::Error::Denied.into()),
    }
}

/// The member join intentionally uses the live epoch.
pub fn access(conn: &Connection, id: Uuid, account: Uuid) -> Result<(Scope, Role), Error> {
    let result = match conn
        .query_row(
            "SELECT archive_stream_id,archive_epoch,member_role FROM archive JOIN member
        ON member_archive_id=archive_id AND member_epoch=archive_epoch
        WHERE archive_id=?1 AND member_account_id=?2",
            params![id, account],
            |r| {
                Ok((
                    r.get::<_, Uuid>(0),
                    r.get::<_, i64>(1),
                    r.get::<_, String>(2),
                ))
            },
        )
        .optional()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (stream, epoch, role) = match result {
        Some((Ok(a), Ok(b), Ok(c))) => (a, b, c),
        Some((Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e))) => return Err(e.into()),
        None => return Err(sillok_core::Error::Denied.into()),
    };
    let role = match parse_role(&role) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok((
        Scope {
            archive: id,
            stream,
            epoch,
        },
        role,
    ))
}

/// A page of authorized archive summaries. Never include a revoked name.
pub fn list(conn: &Connection, account: Uuid) -> Result<Vec<Archive>, Error> {
    let mut statement=match conn.prepare_cached("SELECT archive_id,archive_name,archive_kind,archive_stream_id,archive_epoch,member_role,archive_partial,archive_generation
        FROM archive JOIN member ON member_archive_id=archive_id AND member_epoch=archive_epoch
        WHERE member_account_id=?1 ORDER BY archive_name,archive_id LIMIT 257") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut rows = match statement.query([account]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut out = Vec::new();
    loop {
        let next = match rows.next() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let row = match next {
            Some(value) => value,
            None => break,
        };
        if out.len() >= 256 {
            return Err(sillok_core::Error::Limit.into());
        }
        let archive = match row.get(0) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let name = match row.get(1) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let kind = match row.get(2) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let stream = match row.get(3) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let epoch = match row.get(4) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let label: String = match row.get(5) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let role = match parse_role(&label) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let partial = match row.get(6) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let generation = match row.get(7) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        out.push(Archive {
            scope: Scope {
                archive,
                stream,
                epoch,
            },
            name,
            kind,
            role,
            partial,
            generation,
        });
    }
    Ok(out)
}
