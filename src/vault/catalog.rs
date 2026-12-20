//! Operations on the archive catalog.
use super::{archive, profile::Vault};
use crate::error::SillokError as Error;
use rusqlite::TransactionBehavior;
use uuid::Uuid;
impl Vault {
    /// Visible, enrolled archives only.
    pub fn archives(&self) -> Result<Vec<archive::Archive>, Error> {
        archive::list(&self.conn, self.account)
    }

    /// A local archive is private until explicitly enrolled. Distinct lists use distinct keys.
    pub fn add_archive(&mut self, name: &str, shared: bool) -> Result<Uuid, Error> {
        let id = Uuid::now_v7();
        let kind = if shared { "shared" } else { "private" };
        let tx = match self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let count = match tx.query_row("SELECT count(*) FROM archive", [], |r| r.get::<_, i64>(0)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if count >= 256 {
            return Err(sillok_core::Error::Limit.into());
        }
        match archive::create(&tx, id, name, kind, self.account, &self.device) {
            Ok(_) => {}
            Err(error) => return Err(error),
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
        Ok(id)
    }

    /// Read the generation in the same database as all projections.
    pub fn generation(&self) -> Result<i64, Error> {
        let value = match self
            .conn
            .query_row("SELECT profile_generation FROM profile", [], |row| {
                row.get(0)
            }) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(value)
    }
}
