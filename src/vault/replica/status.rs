//! Operator-visible authentication state is persisted under the vault key.

use crate::{error::SillokError as Error, vault::profile::Vault};
use rusqlite::{OptionalExtension, TransactionBehavior, params};

impl Vault {
    /// Surface browser denial or timeout even if no session has succeeded for this profile yet.
    pub fn signing_in(&mut self, origin: &str, strict: bool) -> Result<(), Error> {
        match self.check_origin(origin, strict) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let tx = match self.conn.transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match tx.execute("INSERT INTO connection(connection_id,connection_origin,connection_strict,connection_error)
            VALUES(1,?1,?2,'waiting_for_browser') ON CONFLICT(connection_id) DO UPDATE SET
            connection_origin=?1,connection_strict=?2,connection_error='waiting_for_browser'",params![origin,strict]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match tx.execute(
            "UPDATE profile SET profile_generation=profile_generation+1",
            [],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    /// Remove bearer material immediately, retaining pinned scopes and queued encrypted work.
    pub fn forget_session(&mut self) -> Result<(), Error> {
        clear_credentials(&mut self.conn)
    }

    /// Status changes are only persisted when changed, so a keepalive never wakes a renderer.
    pub fn connected(&mut self, online: bool, error: Option<&'static str>) -> Result<(), Error> {
        self.connection_state(online, false, error)
    }

    /// Store the active transport without overwriting the preference after a blocked UDP path.
    pub fn connection_state(
        &mut self,
        online: bool,
        active_quic: bool,
        error: Option<&'static str>,
    ) -> Result<(), Error> {
        let tx = match self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let changed = match tx.execute(
            "UPDATE connection SET connection_online=?1,connection_error=?2,connection_active_quic=?3
            WHERE connection_online<>?1 OR connection_error IS NOT ?2 OR connection_active_quic<>?3",
            params![online, error, online && active_quic],
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if changed != 0 {
            match tx.execute(
                "UPDATE profile SET profile_generation=profile_generation+1",
                [],
            ) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    /// Use this preference on the next connection. Both channels share the same TLS policy.
    pub fn set_quic(&mut self, enabled: bool) -> Result<(), Error> {
        let changed = match self.conn.execute(
            "UPDATE connection SET connection_quic=?1 WHERE connection_id=1",
            [enabled],
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if changed == 0 {
            return Err(sillok_core::Error::Reference.into());
        }
        self.connected(false, None)
    }
}

/// A tray and lock-screen safe summary. No archive names, item counts, origin or account.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq)]
pub enum Service {
    #[default]
    Local,
    Connecting,
    Online,
    Queued,
    Paused,
}

impl Service {
    /// A connected service is not an acknowledgement from every member.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Local => "Local only",
            Self::Connecting => "Sync connecting",
            Self::Online => "Sync connected",
            Self::Queued => "Changes queued",
            Self::Paused => "Sync paused",
        }
    }
}

impl Vault {
    /// A single primary-key lookup on generation changes, independent of archive size.
    pub fn service(&self) -> Result<Service, Error> {
        let mut stmt=match self.conn.prepare_cached("SELECT connection_online,connection_error IS NOT NULL,
        EXISTS(SELECT 1 FROM outbox WHERE outbox_kind='service') FROM connection WHERE connection_id=1") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let row = match stmt
            .query_row([], |r| <(bool, bool, bool)>::try_from(r))
            .optional()
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(match row {
            None => Service::Local,
            Some((_, true, _)) => Service::Paused,
            Some((_, _, true)) => Service::Queued,
            Some((true, _, _)) => Service::Online,
            Some((false, _, _)) => Service::Connecting,
        })
    }
}

/// Sign out only on the replacement database when rotating local storage keys.
pub(crate) fn clear_credentials(conn: &mut rusqlite::Connection) -> Result<(), Error> {
    let tx = match conn.transaction_with_behavior(TransactionBehavior::Immediate) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match tx.execute("DELETE FROM credential", []) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match tx.execute(
            "UPDATE connection SET connection_online=0,connection_active_quic=0,connection_error='signed_out'",
            [],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    match tx.execute(
        "UPDATE profile SET profile_generation=profile_generation+1",
        [],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match tx.commit() {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
