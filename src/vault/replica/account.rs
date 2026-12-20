//! Sign-in binds an explicit service origin to one actor and one local device.

use crate::{error::SillokError as Error, vault::profile::Vault};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
#[cfg(not(target_arch = "wasm32"))]
use sillok_wire::account::Session;
#[cfg(target_arch = "wasm32")]
use sillok_wire::web::WebSession as Session;
use sillok_wire::{
    authorization::{Exchange, Pending, Renew},
    device::Device,
};
use zeroize::Zeroizing;

/// Native secret material never enters an IPC response.
pub struct Credentials {
    pub origin: String,
    pub strict: bool,
    pub quic: bool,
    pub session: Session,
}

impl Vault {
    /// Long-lived operations use an independently owned signer only within the trusted helper.
    pub fn worker_device(&self) -> Result<Device, Error> {
        let identity = super::super::credentials::identity(&self.conn);
        match identity {
            Ok((_, device)) => Ok(device),
            Err(error) => Err(error),
        }
    }

    /// Bind a completed browser flow to this local actor and both of its device signing keys.
    pub fn authorize(
        &self,
        pending: Pending,
        code: String,
        state: &str,
        invite: Option<String>,
    ) -> Result<Exchange, Error> {
        let result = match pending.finish(code, state, &self.device, self.account, invite) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(result)
    }

    /// Sign the hash of the rotating session secret. The server accepts one use.
    pub fn renewal(&self, session: &Session) -> Result<Renew, Error> {
        if session.device != self.device.id || session.account != self.account {
            return Err(denied());
        }
        #[cfg(target_arch = "wasm32")]
        let request = session.renew(&self.device);
        #[cfg(not(target_arch = "wasm32"))]
        let request = Renew::create(&self.device, &session.refresh);
        let result = match request {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(result)
    }

    /// Never silently move a profile to a different relay or reduce a pinned transport policy.
    pub fn check_origin(&self, origin: &str, strict: bool) -> Result<(), Error> {
        let row = match self
            .conn
            .query_row(
                "SELECT connection_origin,connection_strict FROM connection WHERE connection_bound=1",
                [],
                |r| <(String, bool)>::try_from(r),
            )
            .optional()
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if row.is_some_and(|(old, was_strict)| old != origin || was_strict && !strict) {
            return Err(Error::operation(
                "origin_pinned",
                "This profile is bound to a different service or stricter policy.",
            ));
        }
        Ok(())
    }

    /// A new, empty installation can adopt an existing account. Existing local history must never be relabeled.
    pub fn save_session(
        &mut self,
        origin: &str,
        strict: bool,
        session: &Session,
    ) -> Result<(), Error> {
        match self.check_origin(origin, strict) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if session.device != self.device.id || session.account.is_nil() {
            return Err(denied());
        }
        let bytes = match serde_json::to_vec(session) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let bytes = Zeroizing::new(bytes);
        let tx = match self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if self.account != session.account {
            let used: bool = match tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM ledger) OR EXISTS(SELECT 1 FROM destination)
                OR EXISTS(SELECT 1 FROM connection WHERE connection_bound=1) OR EXISTS(SELECT 1 FROM membership)",
                [],
                |r| r.get(0),
            ) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if used {
                return Err(Error::operation(
                    "account_mismatch",
                    "Use a new vault to join another account. Existing history was preserved.",
                ));
            }
            match tx.pragma_update(None, "defer_foreign_keys", true) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            match tx.execute(
                "UPDATE member SET member_account_id=?1 WHERE member_account_id=?2",
                params![session.account, self.account],
            ) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            match tx.execute(
                "UPDATE signer SET signer_account_id=?1 WHERE signer_account_id=?2",
                params![session.account, self.account],
            ) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            match crate::vault::root_key::bind_unpublished(&tx, session.account, &self.device) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            match tx.execute(
                "UPDATE profile SET profile_account_id=?1",
                [session.account],
            ) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        match tx.execute("INSERT INTO connection(connection_id,connection_origin,connection_strict,connection_bound) VALUES(1,?1,?2,1)
            ON CONFLICT(connection_id) DO UPDATE SET connection_origin=?1,connection_strict=?2,connection_bound=1,connection_error=NULL",params![origin,strict]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match tx.execute(
            "INSERT INTO credential VALUES(?1,?2,?3,?4) ON CONFLICT(credential_origin)
            DO UPDATE SET credential_secret=?3,credential_expires_ms=?4",
            params![
                origin,
                session.account,
                bytes.as_slice(),
                session.expires.as_millisecond()
            ],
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
        self.account = session.account;
        Ok(())
    }

    /// Restart from a short-lived encrypted session only after the vault is open.
    pub fn credentials(&self) -> Result<Option<Credentials>, Error> {
        let row = match self
            .conn
            .query_row(
                "SELECT connection_origin,connection_strict,credential_secret,connection_quic FROM connection
            JOIN credential ON credential_origin=connection_origin WHERE credential_account_id=?1",
                [self.account],
                |r| <(String,bool,Vec<u8>,bool)>::try_from(r),
            )
            .optional()
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let Some((origin, strict, bytes, quic)) = row else {
            return Ok(None);
        };
        let raw = Zeroizing::new(bytes);
        let session: Session = match serde_json::from_slice(&raw) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if session.account != self.account || session.device != self.device.id {
            return Err(denied());
        }
        Ok(Some(Credentials {
            origin,
            strict,
            session,
            quic,
        }))
    }

    /// The public fingerprint is safe to display during independent approval.
    pub fn fingerprint(&self) -> Result<String, Error> {
        let value = match self.device.identity().fingerprint() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(value)
    }
}

fn denied() -> Error {
    Error::operation(
        "account_mismatch",
        "This credential cannot unlock this profile.",
    )
}
