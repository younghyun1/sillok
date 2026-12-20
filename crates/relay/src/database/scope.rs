//! Bind every authorization decision to a live session and one database transaction.

use super::{
    model::{Access, Principal, Stream},
    schema::{account, audit, device, login, member, stream},
};
use crate::error::{Error, Result};
use diesel::{
    dsl::now,
    prelude::*,
    sql_types::{Bool, Text},
};
use diesel_async::{AsyncPgConnection as Pg, RunQueryDsl};
use jiff::Timestamp;
use uuid::Uuid;

#[declare_sql_function]
extern "SQL" {
    fn set_config(setting: Text, value: Text, local: Bool) -> Text;
    fn current_setting(setting: Text) -> Text;
    fn row_security_active(table_name: Text) -> Bool;
    fn has_table_privilege(table_name: Text, privilege: Text) -> Bool;
    fn has_column_privilege(table_name: Text, column_name: Text, privilege: Text) -> Bool;
    fn has_any_column_privilege(table_name: Text, privilege: Text) -> Bool;
}

/// Refuse a pre-18 cluster, bypass privileges, missing RLS or a migration/owner connection.
pub async fn check_runtime(conn: &mut Pg) -> Result<()> {
    let (version, active, can_truncate): (String, bool, bool) = match diesel::select((
        current_setting("server_version_num"),
        row_security_active("public.stream"),
        has_table_privilege("public.stream", "TRUNCATE"),
    ))
    .get_result(conn)
    .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    use super::schema::maintenance;
    let pending = match maintenance::table
        .find(true)
        .select(maintenance::maintenance_pending)
        .first::<bool>(conn)
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if pending {
        tracing::error!("Pending owner authorizations block service startup");
        return Err(Error::Conflict);
    }
    if !active || can_truncate || !matches!(version.parse::<u32>(),Ok(value) if value>=180000) {
        return Err(Error::Config);
    }
    Ok(())
}

/// Lookup returns no raw login or credential bytes. Revoked tokens have a uniform failure.
pub async fn principal(conn: &mut Pg, access: [u8; 32]) -> Result<Principal> {
    let row = match login::table
        .inner_join(device::table.on(device::device_id.eq(login::login_device_id)))
        .inner_join(account::table.on(account::account_id.eq(device::device_account_id)))
        .filter(login::login_access.eq(&access[..]))
        .filter(login::login_revoked.is_null())
        .filter(login::login_expires.gt(now))
        .filter(device::device_enabled)
        .filter(account::account_enabled)
        .select((
            login::login_id,
            device::device_id,
            account::account_id,
            login::login_expires,
            login::login_strong,
            account::account_admin,
        ))
        .first::<(Uuid, Uuid, Uuid, Timestamp, Timestamp, bool)>(conn)
        .await
        .optional()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match row {
        Some((login, device, account, expires, strong, admin)) => Ok(Principal {
            login,
            device,
            account,
            expires,
            strong,
            admin,
            access,
        }),
        None => Err(Error::Unauthorized),
    }
}

impl Principal {
    /// Recheck expiry and revocation after entering the transaction, including on live connections.
    pub async fn bind(&self, conn: &mut Pg) -> Result<()> {
        let valid = match login::table
            .inner_join(device::table.on(device::device_id.eq(login::login_device_id)))
            .inner_join(account::table.on(account::account_id.eq(device::device_account_id)))
            .filter(login::login_id.eq(self.login))
            .filter(login::login_access.eq(&self.access[..]))
            .filter(login::login_revoked.is_null())
            .filter(login::login_expires.gt(now))
            .filter(device::device_id.eq(self.device))
            .filter(account::account_id.eq(self.account))
            .filter(account::account_enabled)
            .filter(device::device_enabled)
            .select((
                set_config("sillok.account", self.account.to_string(), true),
                set_config("sillok.device", self.device.to_string(), true),
                set_config("sillok.manager", "", true),
            ))
            .first::<(String, String, String)>(conn)
            .await
            .optional()
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if valid.is_none() {
            return Err(Error::Unauthorized);
        }
        Ok(())
    }

    /// Only owner-verified transitions can activate the manager setting.
    pub(super) async fn manage(&self, conn: &mut Pg, id: Uuid) -> Result<()> {
        match self.recent() {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let _: String = match diesel::select(set_config("sillok.manager", id.to_string(), true))
            .get_result(conn)
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(())
    }

    /// Re-read the grant after taking the stream lock. An epoch change may have revoked it.
    pub(super) async fn coauthor(&self, conn: &mut Pg, id: Uuid, signer: Uuid) -> Result<()> {
        let setting = diesel::select(set_config("sillok.relay_signer", signer.to_string(), true));
        let _: String = match setting.get_result(conn).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let authorized = match member::table
            .inner_join(device::table.on(device::device_id.eq(member::member_device_id)))
            .filter(member::member_stream_id.eq(id))
            .filter(member::member_device_id.eq(signer))
            .filter(member::member_account_id.eq(self.account))
            .filter(member::member_accepted)
            .filter(member::member_role.eq(super::model::Membership::Owner))
            .filter(device::device_enabled)
            .select(device::device_id)
            .for_share()
            .first::<Uuid>(conn)
            .await
            .optional()
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if authorized != Some(signer) {
            return Err(Error::Forbidden);
        }
        Ok(())
    }

    /// Resolve the calling device within the current transaction's RLS scope.
    pub async fn access(&self, conn: &mut Pg, id: Uuid) -> Result<Access> {
        let access = match member::table
            .find((id, self.device))
            .filter(member::member_account_id.eq(self.account))
            .select(Access::as_select())
            .first(conn)
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(access)
    }

    /// Read only the active membership needed to deliver content-free notifications.
    pub(super) async fn notify(&self, conn: &mut Pg, id: Uuid) -> Result<()> {
        match self.bind(conn).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let member = match self.access(conn, id).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if !member.member_accepted {
            return Err(Error::Forbidden);
        }
        let _: String = match diesel::select(set_config("sillok.wake", id.to_string(), true))
            .get_result(conn)
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(())
    }

    /// A consistent head lock prevents holes during append, rotation and authorization.
    pub async fn lock(&self, conn: &mut Pg, id: Uuid) -> Result<(Stream, Access)> {
        match self.bind(conn).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let stream = match stream::table
            .find(id)
            .for_update()
            .select(Stream::as_select())
            .first(conn)
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let member = match self.access(conn, id).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if !member.member_accepted {
            return Err(Error::Forbidden);
        }
        Ok((stream, member))
    }

    /// The audit log records security-relevant transitions without ciphertext or raw credentials.
    pub async fn record(
        &self,
        conn: &mut Pg,
        stream: Option<Uuid>,
        kind: &'static str,
    ) -> Result<()> {
        match diesel::insert_into(audit::table)
            .values((
                audit::audit_actor_id.eq(self.account),
                audit::audit_device_id.eq(self.device),
                audit::audit_stream_id.eq(stream),
                audit::audit_kind.eq(kind),
            ))
            .execute(conn)
            .await
        {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }
}

/// A maintenance credential must see all streams, including empty and unrelated ones.
pub(super) async fn privileged(cx: &mut Pg) -> Result<()> {
    // Reject owner and administrator credentials even on an isolated restore.
    let forbidden = match diesel::select(
        row_security_active("public.stream")
            .or(row_security_active("public.recovery"))
            .or(has_table_privilege("public.stream", "TRUNCATE"))
            .or(has_any_column_privilege("public.authenticator", "SELECT"))
            .or(has_any_column_privilege("public.passkey", "SELECT"))
            .or(has_column_privilege("public.recovery", "recovery_body", "UPDATE").eq(false)),
    )
    .get_result::<bool>(cx)
    .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if forbidden {
        return Err(Error::Forbidden);
    }
    Ok(())
}
/// Grant visibility to this revoked installation's membership rows until transaction end.
pub(super) async fn retiring(cx: &mut Pg, id: Uuid) -> Result<()> {
    match diesel::select(set_config("sillok.retiring", id.to_string(), true))
        .get_result::<String>(cx)
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
