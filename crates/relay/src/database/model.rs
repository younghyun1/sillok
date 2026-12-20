//! Checked row types for scoped stream and authentication paths.

use super::schema::{login, member, stream};
use diesel::{Queryable, Selectable};
use jiff::Timestamp;
use sillok_core::policy::{Role, Scope};
use uuid::Uuid;

/// Stable authorization roles. Database enum ordering never decides permissions.
#[derive(Debug, Copy, Clone, PartialEq, Eq, diesel_derive_enum::DbEnum)]
#[ExistingTypePath = "crate::database::schema::MemberRoleKind"]
pub enum Membership {
    Viewer,
    Participant,
    Editor,
    Owner,
}

impl From<Role> for Membership {
    fn from(value: Role) -> Self {
        match value {
            Role::Viewer => Self::Viewer,
            Role::Participant => Self::Participant,
            Role::Editor => Self::Editor,
            Role::Owner => Self::Owner,
        }
    }
}
impl From<Membership> for Role {
    fn from(value: Membership) -> Self {
        match value {
            Membership::Viewer => Self::Viewer,
            Membership::Participant => Self::Participant,
            Membership::Editor => Self::Editor,
            Membership::Owner => Self::Owner,
        }
    }
}

#[derive(Selectable, Queryable)]
#[diesel(table_name=member,check_for_backend(diesel::pg::Pg))]
pub struct Access {
    pub member_stream_id: Uuid,
    pub member_device_id: Uuid,
    pub member_account_id: Uuid,
    pub member_role: Membership,
    pub member_joined: i64,
    pub member_since: i64,
    pub member_after: i64,
    pub member_accepted: bool,
}

#[derive(Selectable, Queryable)]
#[diesel(table_name=stream,check_for_backend(diesel::pg::Pg))]
pub struct Stream {
    pub stream_id: Uuid,
    pub stream_archive_id: Uuid,
    pub stream_epoch: i64,
    pub stream_generation: Uuid,
    pub stream_position: i64,
    pub stream_pin: Vec<u8>,
    pub stream_creator_id: Uuid,
    pub stream_members: i32,
    pub stream_bytes: i64,
}

impl Stream {
    /// Recover the precise current routing context.
    pub fn scope(&self) -> Scope {
        Scope {
            archive: self.stream_archive_id,
            stream: self.stream_id,
            epoch: self.stream_epoch,
        }
    }
}

#[derive(Selectable, Queryable)]
#[diesel(table_name=login,check_for_backend(diesel::pg::Pg))]
pub struct Session {
    pub login_id: Uuid,
    pub login_device_id: Uuid,
    pub login_expires: Timestamp,
    pub login_strong: Timestamp,
    pub login_end: Timestamp,
    pub login_revoked: Option<Timestamp>,
}

/// A bearer hash is revalidated against the database inside each scoped transaction.
#[derive(Copy, Clone)]
pub struct Principal {
    pub account: Uuid,
    pub device: Uuid,
    pub login: Uuid,
    pub access: [u8; 32],
    pub expires: Timestamp,
    pub strong: Timestamp,
    pub admin: bool,
}
