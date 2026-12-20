//! Operator-visible authentication state is persisted under the vault key.

use crate::{error::SillokError as Error, vault::profile::Vault};
use rusqlite::{TransactionBehavior, params};

impl Vault {
    /// Remove bearer material immediately, retaining pinned scopes and queued encrypted work.
    pub fn forget_session(&mut self) -> Result<(), Error> {
        let tx = match self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match tx.execute("DELETE FROM credential", []) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match tx.execute(
            "UPDATE connection SET connection_online=0,connection_error='signed_out'",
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

    /// Status changes are only persisted when changed, so a keepalive never wakes a renderer.
    pub fn connected(&mut self, online: bool, error: Option<&'static str>) -> Result<(), Error> {
        let tx = match self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let changed = match tx.execute(
            "UPDATE connection SET connection_online=?1,connection_error=?2
            WHERE connection_online<>?1 OR connection_error IS NOT ?2",
            params![online, error],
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

    /// Policy changes are explicit. The next subscription must succeed with this transport.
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
